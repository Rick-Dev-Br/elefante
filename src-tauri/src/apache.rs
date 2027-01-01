// Apache: certificado local (CA própria + SAN de todos os sites) e geração do httpd.conf com os vhosts.
use super::*;

fn openssl(bin: &Path, conf: &Path, args: &[&str]) -> Result<(), String> {
    let out = Command::new(bin)
        .args(args)
        .env("OPENSSL_CONF", conf)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("openssl: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("openssl falhou: {}", String::from_utf8_lossy(&out.stderr)))
    }
}

// CA própria (criada uma vez) + 1 certificado com SAN de todos os sites.
// Refeito só quando a lista de hosts muda. Retorna (cert, chave).
// ponytail: cert vale 825 dias; apagar <app_data>/ssl/san.txt força renovar
pub fn ensure_cert(home: &Path, c: &Cfg, apache_root: &Path) -> Result<(String, String), String> {
    let dir = home.join("ssl");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ossl = apache_root.join("bin/openssl.exe");
    let cnf = dir.join("openssl.cnf");
    // as extensões da CA vão aqui, e não por -addext: o OpenSSL 1.0.2 (Apache 2.4.38) não tem essa opção, e há
    // openssl.exe que trava com ela depois de gravar o arquivo
    let ca_ext = "[ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n";
    fs::write(&cnf, format!("[req]\ndistinguished_name=dn\nprompt=no\n[dn]\nCN=localhost\n{ca_ext}")).map_err(|e| e.to_string())?;
    let p = |n: &str| dir.join(n).to_string_lossy().to_string();

    if !dir.join("ca.crt").exists() {
        openssl(&ossl, &cnf, &[
            "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", &p("ca.key"), "-out", &p("ca.crt"),
            "-days", "3650", "-subj", "/CN=Elefante Local CA", "-extensions", "ca",
        ])?;
    }
    let mut hosts = vec!["localhost".to_string(), c.domain.clone(), format!("*.{}", c.domain)];
    // curinga cobre só 1 nível: nomes com ponto (ex.: meu.site) precisam de entrada própria
    hosts.extend(nomes_dos_sites(c).iter().map(|n| format!("{n}.{}", c.domain)));
    let san = hosts.iter().map(|h| format!("DNS:{h}")).collect::<Vec<_>>().join(",");

    let ok = dir.join("site.crt").exists() && fs::read_to_string(dir.join("san.txt")).map(|s| s == san).unwrap_or(false);
    if !ok {
        openssl(&ossl, &cnf, &[
            "req", "-new", "-newkey", "rsa:2048", "-nodes", "-keyout", &p("site.key"), "-out", &p("site.csr"),
            "-subj", "/CN=localhost",
        ])?;
        fs::write(
            dir.join("ext.cnf"),
            format!("subjectAltName={san}\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n"),
        )
        .map_err(|e| e.to_string())?;
        openssl(&ossl, &cnf, &[
            "x509", "-req", "-in", &p("site.csr"), "-CA", &p("ca.crt"), "-CAkey", &p("ca.key"), "-CAcreateserial",
            "-out", &p("site.crt"), "-days", "825", "-sha256", "-extfile", &p("ext.cnf"),
        ])?;
        fs::write(dir.join("san.txt"), &san).map_err(|e| e.to_string())?;
    }
    Ok((fwd(&dir.join("site.crt")), fwd(&dir.join("site.key"))))
}

// Módulo do Apache de uma pasta do PHP: (módulo, dll do PHP, nome no LoadModule). Só a TS tem, e o nome muda com a
// versão maior: php5apache2_4.dll + php5ts.dll (5.x), php7... (7.x), php8... (8.x, que trocou o nome para php_module).
// O módulo só serve se for da mesma família do Apache: o VC11 (PHP 5.5/5.6, Apache 2.4.38 VC11) só carrega no VC11, e
// do VC14 ao VS18 todos convivem. Fora da família, o Apache roda esse PHP pelo php-cgi, que a pasta TS também traz.
pub fn modulo_apache(php: &Path, apache: &Path) -> Option<(PathBuf, PathBuf, &'static str)> {
    [("php8", "php_module"), ("php7", "php7_module"), ("php5", "php5_module")]
        .into_iter()
        .map(|(p, nome)| (php.join(format!("{p}apache2_4.dll")), php.join(format!("{p}ts.dll")), nome))
        .find(|(modulo, _, _)| modulo.exists())
        .filter(|(modulo, _, _)| vc11(modulo) == vc11(&apache.join("bin").join("libhttpd.dll")))
}

// Compilado com o Visual C++ 2012 (VC11): importa o msvcr110.dll. Pelo conteúdo, não pelo nome da pasta, que pode
// ter sido renomeada. O módulo, o php.exe e o libhttpd.dll são pequenos (menos de 1 MB).
pub fn vc11(arquivo: &Path) -> bool {
    fs::read(arquivo).is_ok_and(|b| b.windows(12).any(|w| w.eq_ignore_ascii_case(b"msvcr110.dll")))
}

// PHP ativo sem módulo que sirva neste Apache (NTS, ou TS de outra família): o Apache roda o PHP num php-cgi próprio,
// por FastCGI, como o Nginx.
pub fn usa_fastcgi(c: &Cfg) -> bool {
    let b = Path::new(&c.bin);
    modulo_apache(&b.join("php").join(&c.php), &b.join("apache").join(&c.apache)).is_none()
}

// Como o Apache roda o PHP: pelo módulo (TS da mesma família) ou passando o .php para o php-cgi.
fn conf_php(root: &Path, php: &Path) -> String {
    if let Some((modulo, php_ts, nome)) = modulo_apache(php, root) {
        // LoadFile: o Windows procura o php8ts.dll (ou php7ts, php5ts) primeiro na pasta do httpd.exe. Se lá tiver o de
        // outra versão (há ferramentas que copiam pra lá ao trocar de PHP), o Apache cai ao iniciar. Carregando antes, vale o certo.
        return format!(
            "LoadFile \"{}\"\nLoadModule {nome} \"{}\"\nPHPIniDir \"{}\"\nAddHandler application/x-httpd-php .php\n",
            fwd(&php_ts),
            fwd(&modulo),
            fwd(php)
        );
    }
    fcgi(PHP_CGI_APACHE)
}

// Passa o .php para o php-cgi da porta. Também dentro do vhost de um site com PHP próprio: lá o SetHandler vale mais
// que o AddHandler do módulo.
// A barra depois da porta é obrigatória no Windows: sem ela, o "C:" do arquivo gruda no endereço ("porta 9124c:").
// O Apache manda o SCRIPT_FILENAME como /C:/... (ou com o proxy:fcgi:// na frente), que o php-cgi não acha: a
// regra deixa só o caminho a partir do disco.
// mod_proxy e mod_proxy_fcgi entram com os outros módulos (write_apache)
fn fcgi(porta: u16) -> String {
    format!(
        "<FilesMatch \"\\.php$\">\n  SetHandler \"proxy:fcgi://127.0.0.1:{porta}/\"\n</FilesMatch>\n\
ProxyFCGISetEnvIf \"reqenv('SCRIPT_FILENAME') =~ m#^(?:proxy:fcgi://[^/]+)?/([A-Za-z]:/.*)#\" SCRIPT_FILENAME \"$1\"\n"
    )
}

// localhost/adminer, só para quem está nesta máquina, mesmo com o Apache aberto na rede. Vazio sem o Adminer na bin.
// O nome do host também é conferido: uma página da internet que aponta o próprio nome para 127.0.0.1 (DNS rebinding)
// chega pelo IP desta máquina, mas com o nome dela.
fn conf_adminer(c: &Cfg) -> String {
    let d = Path::new(&c.bin).join("adminer");
    if !d.join("index.php").is_file() {
        return String::new();
    }
    format!(
        r#"  Alias /adminer "{d}"
  <Directory "{d}">
    <RequireAll>
      Require local
      Require expr "%{{HTTP_HOST}} =~ /^(localhost|127\.0\.0\.1|\[::1\])(:[0-9]+)?$/i"
    </RequireAll>
  </Directory>
"#,
        d = fwd(&d)
    )
}

// Tudo vai para o servidor de desenvolvimento, inclusive o WebSocket do recarregar sozinho (HMR do Vite). O Host
// segue como 127.0.0.1:<porta>, que o Vite aceita sem allowedHosts. O Location libera o que a regra geral bloqueia
// para os arquivos do disco (/node_modules/.vite/...): quem responde é o servidor de desenvolvimento.
fn corpo_proxy(porta: u16) -> String {
    format!(
        "  RewriteEngine On\n  RewriteCond %{{HTTP:Upgrade}} websocket [NC]\n  RewriteRule ^/(.*) ws://127.0.0.1:{porta}/$1 [P,L]\n\
  ProxyPass / http://127.0.0.1:{porta}/\n  ProxyPassReverse / http://127.0.0.1:{porta}/\n  <Location \"/\">\n    Require all granted\n  </Location>\n"
    )
}

pub fn comando(c: &Cfg, conf: &Path) -> Command {
    let mut cmd = Command::new(Path::new(&c.bin).join("apache").join(&c.apache).join("bin/httpd.exe"));
    cmd.arg("-f").arg(conf).env(SMTP_DO_SENDMAIL, smtp_mailpit(c)).env("PATH", path_do_apache(c));
    cmd
}

pub fn write_apache(home: &Path, c: &Cfg) -> Result<PathBuf, String> {
    let root = Path::new(&c.bin).join("apache").join(&c.apache);
    let php = Path::new(&c.bin).join("php").join(&c.php);
    if !root.join("bin/httpd.exe").exists() {
        return Err(format!("Apache não encontrado em {}", fwd(&root)));
    }
    fs::create_dir_all(&c.www).map_err(|e| format!("criar {}: {e}", c.www))?;
    let dir = home.join("apache");
    let sites_dir = dir.join("sites");
    let _ = fs::remove_dir_all(&sites_dir);
    fs::create_dir_all(&sites_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(home.join("logs")).map_err(|e| e.to_string())?;
    // ponytail: sem rotação; só zera o log de acessos no início se passar de 20 MB
    let acc = home.join("logs/apache-access.log");
    if fs::metadata(&acc).map(|m| m.len() > 20_000_000).unwrap_or(false) {
        let _ = fs::remove_file(&acc);
    }

    let mods: String = [
        "access_compat", "alias", "authz_core", "authz_host", "autoindex", "dir", "env", "headers",
        "log_config", "mime", "proxy", "proxy_fcgi", "proxy_http", "proxy_wstunnel", "rewrite", "setenvif",
    ]
    .iter()
    .filter(|m| root.join(format!("modules/mod_{m}.so")).exists())
    .map(|m| format!("LoadModule {m}_module \"{}/modules/mod_{m}.so\"\n", fwd(&root)))
    .collect();

    let sites = list_sites(c);
    let cert = if c.ssl { Some(ensure_cert(home, c, &root)?) } else { None };
    let ssl_conf = if cert.is_some() {
        format!(
            "LoadModule socache_shmcb_module \"{r}/modules/mod_socache_shmcb.so\"\nLoadModule ssl_module \"{r}/modules/mod_ssl.so\"\nListen {}:{}\nSSLSessionCache \"shmcb:{}/ssl_scache(512000)\"\n",
            c.ip("apache"),
            c.https_port,
            fwd(&dir),
            r = fwd(&root)
        )
    } else {
        String::new()
    };

    let conf = format!(
        r#"ServerRoot "{root}"
Listen {ip}:{port}
ServerName localhost:{port}
{mods}{ssl_conf}
{php_conf}DirectoryIndex index.php index.html
TypesConfig "{root}/conf/mime.types"
ErrorLog "{logs}/apache-error.log"
LogLevel warn
LogFormat "%h %{{%H:%M:%S}}t \"%r\" %>s %b %Dus" elefante
CustomLog "{logs}/apache-access.log" elefante
AcceptFilter http none
AcceptFilter https none
EnableSendfile Off
EnableMMAP Off
# o padrão de 60 s cortaria com 504 o PHP parado num breakpoint do Xdebug (o Nginx espera o mesmo tempo)
<IfModule proxy_module>
  ProxyTimeout 300
</IfModule>
PidFile "{dir}/httpd.pid"
# endereço com parte começando por ponto (.env, .git/config) nunca é servido; o .well-known (ACME, apps) fica
<LocationMatch "/\.(?!well-known)">
  Require all denied
</LocationMatch>
# o mesmo pelo nome real do arquivo: no Windows, /ENV~1 é o nome curto (8.3) do .env e passaria pela regra acima
<FilesMatch "^\.">
  Require all denied
</FilesMatch>
<LocationMatch "~[0-9]">
  Require all denied
</LocationMatch>
# só o arquivo que existe: uma rota do projeto como /relatorio.log segue para o index.php
<FilesMatch "(?i){NAO_SERVIR}">
  Require expr "! -f %{{REQUEST_FILENAME}}"
</FilesMatch>
Include "{dir}/sites/*.conf"
{do_usuario}"#,
        do_usuario = include_geral(&dir, "Include \"{}/*.conf\"\n"),
        php_conf = conf_php(&root, &php),
        root = fwd(&root),
        ip = c.ip("apache"),
        port = c.http_port,
        logs = fwd(&home.join("logs")),
        dir = fwd(&dir),
    );
    // Lista de arquivos só no localhost e só nesta máquina: um site compartilhado mostraria as pastas dele na internet.
    let lista = if c.ip("apache") == "127.0.0.1" { "Indexes " } else { "" };
    let pasta = |doc: &str, indexes: &str| {
        format!("  DocumentRoot \"{doc}\"\n  <Directory \"{doc}\">\n    Options {indexes}FollowSymLinks\n    AllowOverride All\n    Require all granted\n  </Directory>\n")
    };
    // http + (se SSL ligado) https do mesmo site
    let vhost = |name: &str, corpo: &str| {
        let block = |port: u16, ssl: &str| format!("<VirtualHost *:{port}>\n  ServerName {name}\n{ssl}{corpo}</VirtualHost>\n");
        let mut s = block(c.http_port, "");
        if let Some((crt, key)) = &cert {
            s += &block(c.https_port, &format!("  SSLEngine on\n  SSLCertificateFile \"{crt}\"\n  SSLCertificateKeyFile \"{key}\"\n"));
        }
        s
    };
    // pelo rewrite, e não por Require: um Require aqui valeria no lugar das regras gerais que barram o .env e o .git
    let so_nome_local = format!("  RewriteEngine On\n  RewriteCond %{{HTTP_HOST}} \"!^({})(:[0-9]+)?$\" [NC]\n  RewriteRule ^ - [F]\n", nomes_do_padrao(c));
    // o Adminer só no localhost: nos sites dos projetos, uma rota /adminer continua sendo do projeto
    let localhost = vhost("localhost", &(so_nome_local + &pasta(&c.www.replace('\\', "/"), lista))).replace("</VirtualHost>", &format!("{}</VirtualHost>", conf_adminer(c)));
    fs::write(sites_dir.join("00-default.conf"), localhost)
        .map_err(|e| e.to_string())?;
    // site com PHP próprio: o php-cgi da versão dele (php_cgis)
    let extras = php_extras(c);
    for s in &sites {
        let php = porta_php_do_site(c, &extras, PHP_CGI_SITES_APACHE, s).map(fcgi).unwrap_or_default();
        let do_usuario = include_do_site(&dir, &s.name, "  Include \"{}\"\n");
        fs::write(sites_dir.join(format!("auto.{}.conf", s.name)), vhost(&format!("{}.{}", s.name, c.domain), &(pasta(&s.root, "") + &php + &do_usuario)))
            .map_err(|e| e.to_string())?;
    }
    for p in list_proxies(c) {
        fs::write(sites_dir.join(format!("proxy.{}.conf", p.name)), vhost(&format!("{}.{}", p.name, c.domain), &corpo_proxy(p.porta)))
            .map_err(|e| e.to_string())?;
    }
    let f = dir.join("httpd.conf");
    fs::write(&f, conf).map_err(|e| e.to_string())?;
    Ok(f)
}

