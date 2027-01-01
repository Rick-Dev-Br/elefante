// Nginx: roda junto com o Apache ou no lugar dele, nas portas próprias (padrão 8080/8443). Mesmos sites e certificado.
// O PHP roda no php-cgi via FastCGI (no Windows não existe php-fpm).
use super::*;

pub fn write_nginx(home: &Path, c: &Cfg) -> Result<PathBuf, String> {
    let root = Path::new(&c.bin).join("nginx").join(&c.nginx);
    if !root.join("nginx.exe").exists() {
        return Err(format!("Nginx não encontrado em {}", fwd(&root)));
    }
    fs::create_dir_all(&c.www).map_err(|e| format!("criar {}: {e}", c.www))?;
    let dir = home.join("nginx");
    let sites_dir = dir.join("sites");
    let _ = fs::remove_dir_all(&sites_dir);
    for d in [&sites_dir, &dir.join("temp"), &home.join("logs")] {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }

    let sites = list_sites(c);
    // mesmo certificado do Apache, gerado com o openssl.exe que vem com ele
    let cert = if c.ssl {
        let ap = Path::new(&c.bin).join("apache").join(&c.apache);
        if !ap.join("bin/openssl.exe").exists() {
            return Err("O HTTPS usa o openssl.exe do Apache: instale o Apache (não precisa ligar) ou desligue o HTTPS nas Preferências.".into());
        }
        Some(apache::ensure_cert(home, c, &ap)?)
    } else {
        None
    };

    let ng = fwd(&root);
    // localhost/adminer, só para quem está nesta máquina; o ^~ impede o location do .php do site de pegar o pedido.
    // O nome do host também é conferido (DNS rebinding: o pedido chega pelo IP desta máquina, mas com o nome de fora).
    // O if vai nos dois location: o de dentro não herda o return do de fora.
    let ad = Path::new(&c.bin).join("adminer");
    let adminer = if ad.join("index.php").is_file() {
        let host = r#"if ($host !~* "^(localhost|127\.0\.0\.1|\[::1\])$") { return 403; }"#;
        format!(
            r#"  location = /adminer {{ return 301 /adminer/; }}
  location ^~ /adminer/ {{
    alias "{d}/";
    index index.php;
    allow 127.0.0.1;
    allow ::1;
    deny all;
    {host}
    location ~ \.php$ {{
      {host}
      fastcgi_pass 127.0.0.1:{PHP_CGI};
      include "{ng}/conf/fastcgi.conf";
      fastcgi_param SCRIPT_FILENAME $request_filename;
    }}
  }}
"#,
            d = fwd(&ad)
        )
    } else {
        String::new()
    };
    let ip = c.ip("nginx");
    let listen = |default: &str| {
        let mut l = format!("  listen {ip}:{}{default};\n", c.nginx_http_port);
        if let Some((crt, key)) = &cert {
            l += &format!("  listen {ip}:{} ssl{default};\n  ssl_certificate \"{crt}\";\n  ssl_certificate_key \"{key}\";\n", c.nginx_https_port);
        }
        l
    };
    let server = |name: &str, doc: &str, default: &str, extra: &str, cgi: u16| {
        let autoindex = if !default.is_empty() && ip == "127.0.0.1" { "on" } else { "off" }; // só no localhost (igual ao Apache)
        let listen = listen(default);
        // sem .htaccess no Nginx: o que não for arquivo cai no index.php (Laravel, WordPress, Symfony)
        format!(
            r#"server {{
{listen}  server_name {name};
  root "{doc}";
  index index.php index.html;
  autoindex {autoindex};
  location ~ /\.(?!well-known) {{ deny all; }}
{extra}  location ~* "{NAO_SERVIR}" {{
    if (-f $request_filename) {{ return 403; }}
    try_files $uri $uri/ /index.php?$query_string;
  }}
  location / {{ try_files $uri $uri/ /index.php?$query_string; }}
  location ~ \.php$ {{
    try_files $uri =404;
    fastcgi_pass 127.0.0.1:{cgi};
    fastcgi_read_timeout 300;
    include "{ng}/conf/fastcgi.conf";
  }}
}}
"#
        )
    };
    let so_nome_local = format!("  if ($host !~* \"^({})$\") {{ return 403; }}\n", nomes_do_padrao(c));
    fs::write(sites_dir.join("00-default.conf"), server("localhost", &c.www.replace('\\', "/"), " default_server", &(so_nome_local + &adminer), PHP_CGI))
        .map_err(|e| e.to_string())?;
    // site com PHP próprio: o php-cgi da versão dele (php_cgis)
    let extras = php_extras(c);
    for s in &sites {
        let cgi = porta_php_do_site(c, &extras, PHP_CGI_SITES, s).unwrap_or(PHP_CGI);
        let do_usuario = include_do_site(&dir, &s.name, "  include \"{}\";\n");
        fs::write(sites_dir.join(format!("auto.{}.conf", s.name)), server(&format!("{}.{}", s.name, c.domain), &s.root, "", &do_usuario, cgi))
            .map_err(|e| e.to_string())?;
    }
    // proxy: tudo para o servidor de desenvolvimento, com o WebSocket do HMR
    for p in list_proxies(c) {
        let srv = format!(
            r#"server {{
{listen}  server_name {name}.{dom};
  location / {{
    proxy_pass http://127.0.0.1:{porta};
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection $connection_upgrade;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_read_timeout 300;
  }}
}}
"#,
            listen = listen(""),
            name = p.name,
            dom = c.domain,
            porta = p.porta
        );
        fs::write(sites_dir.join(format!("proxy.{}.conf", p.name)), srv).map_err(|e| e.to_string())?;
    }

    let conf = format!(
        r#"worker_processes 1;
pid "{d}/nginx.pid";
events {{ worker_connections 1024; }}
http {{
  include "{ng}/conf/mime.types";
  default_type application/octet-stream;
  sendfile off;
  # sem limite aqui: quem decide é o upload_max_filesize e o post_max_size do php.ini, como no Apache
  client_max_body_size 0;
  server_names_hash_bucket_size 128;
  map $http_upgrade $connection_upgrade {{ default upgrade; '' close; }}
  access_log "{logs}/nginx-access.log";
  error_log "{logs}/nginx-error.log" warn;
  include "{d}/sites/*.conf";
{do_usuario}}}
"#,
        do_usuario = include_geral(&dir, "  include \"{}/*.conf\";\n"),
        d = fwd(&dir),
        logs = fwd(&home.join("logs")),
    );
    let f = dir.join("nginx.conf");
    fs::write(&f, conf).map_err(|e| e.to_string())?;
    Ok(f)
}

pub fn comando(home: &Path, c: &Cfg) -> Command {
    let mut cmd = Command::new(Path::new(&c.bin).join("nginx").join(&c.nginx).join("nginx.exe"));
    // caminhos relativos: o nginx.exe lê os argumentos no charset do Windows e não abre pasta com acento (usuário José)
    cmd.current_dir(home.join("nginx")).args(["-p", "./", "-c", "nginx.conf", "-e", "../logs/nginx-error.log"]);
    cmd
}

// Sobe os php-cgi (o do PHP ativo e um por versão escolhida em algum site; param junto com o Nginx) e devolve o
// processo do Nginx.
pub fn start(st: &App, c: &Cfg, logs: &Path) -> Result<Child, String> {
    write_nginx(&st.home, c)?;
    subir_php_cgis(st, c, logs, "nginx")?;
    spawn(comando(&st.home, c), &logs.join("nginx.out"), &portas(c, "nginx")).inspect_err(|_| parar_php_cgis(st, "nginx"))
}
