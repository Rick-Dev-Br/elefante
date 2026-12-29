// Componentes (Apache, PHP, MariaDB, PostgreSQL, Composer, HeidiSQL, Mailpit, Redis, Memcached, Node, Git, Python, PIE, ngrok, Cmder): baixados das fontes oficiais para <bin>.
use super::*;
use crate::project::run;

// ---- componentes (Apache, PHP, MariaDB...) baixados das fontes oficiais para <bin> ----

struct Pkg {
    id: &'static str,
    label: String,
    url: String,
    sha256: Option<String>, // publicado pela fonte; quando existe, o download é conferido
    mb: u32,
    dir: PathBuf,
    check: &'static str, // arquivo que prova que está instalado
    top: String,         // pasta dentro do zip que contém tudo ("" = o zip já é "plano")
}

// ponytail: versões fixas aqui; para atualizar, troque url/label (a pasta usa os nomes do config.json)
fn pkgs(c: &Cfg) -> Vec<Pkg> {
    let b = Path::new(&c.bin);
    let pkg = |id, label: &str, mb, check, top: &str, dir, url: &str| Pkg { id, label: label.to_string(), url: url.to_string(), sha256: None, mb, check, top: top.to_string(), dir };
    let com = |sha: &str, p: Pkg| Pkg { sha256: Some(sha.to_string()), ..p };
    let mut v = vec![
        com("2cd1f349b6705e43e784e876a233eeb1a859fa6b8abc693a91f87b35a368f7f9", pkg("apache", "Apache 2.4.66", 11, "bin/httpd.exe", "Apache24", b.join("apache").join(&c.apache),
            "https://www.apachelounge.com/download/VS17/binaries/httpd-2.4.66-251206-Win64-VS17.zip")),
        com("d330ec78316846eb34635bd4f84f0faac78245127e07fab78448478a7ee2b1d6", pkg("php", "PHP 8.4.29", 34, "php.exe", "", b.join("php").join(&c.php),
            "https://windows.php.net/downloads/releases/archives/php-8.4.29-Win32-vs17-x64.zip")),
        // o nginx.org publica assinatura PGP, e não sha256: este é o do zip com a assinatura conferida
        com("db8c7a529f84c819702bd1c50926b27d961a48b4f72fc7c46b30314fc2bbfd7c", pkg("nginx", "Nginx 1.28.0", 2, "nginx.exe", "nginx-1.28.0", b.join("nginx").join(&c.nginx),
            "https://nginx.org/download/nginx-1.28.0.zip")),
        com("a4e5cd01587d1662728f0cf0d8bb3d1aaedc6861b272cec18f504ab4ba8b2f72", pkg("mysql", "MariaDB 10.6.28", 84, "bin/mysqld.exe", "mariadb-10.6.28-winx64", b.join("mysql").join(&c.mysql),
            "https://archive.mariadb.org/mariadb-10.6.28/winx64-packages/mariadb-10.6.28-winx64.zip")),
        // binários oficiais (EDB, o link da página de download do postgresql.org), com o sha256 publicado ao lado
        Pkg {
            sha256: Some("bc397f1e58f018e364262074c2e9d960f6169e7436892dbe6e73313d1bb201ff".into()),
            ..pkg("postgres", "PostgreSQL 19.0", 69, "bin/postgres.exe", "pgsql", b.join("postgresql").join("postgresql-19.0"),
                "https://get.enterprisedb.com/postgresql/postgresql-19.0-1-windows-x64-binaries.zip")
        },
        pkg("composer", "Composer", 4, "composer.phar", "", b.join("composer"),
            "https://getcomposer.org/download/latest-stable/composer.phar"),
        com("fecb76a69e29a53ea05b1d57fc2f7b7aaed5b8f889556c6eca545e2a800df1ab", pkg("heidisql", "HeidiSQL 12.21", 28, "heidisql.exe", "", b.join("heidisql"),
            "https://github.com/HeidiSQL/HeidiSQL/releases/download/v12.21/HeidiSQL_12.21_64_Portable.zip")),
        com("9637e21c02b33185fe69268ba05317152a5d8ac7877115e8a70e29b7e199e8dc", pkg("mailpit", "Mailpit 1.31.5", 10, "mailpit.exe", "", b.join("mailpit").join("mailpit-1.31.5"),
            "https://github.com/axllent/mailpit/releases/download/v1.31.5/mailpit-windows-amd64.zip")),
        // O Redis não publica build para Windows: este é o do projeto redis-windows (o código oficial compilado com
        // MSYS2). Sem fonte oficial, o download só vale se bater com o sha256 publicado na release.
        Pkg {
            sha256: Some("af16df340525b431e9ec8dabfd625d5e7a233f82805b5418819904ea909c447f".into()),
            ..pkg("redis", "Redis 8.10.3", 14, "redis-server.exe", "Redis-8.10.3-Windows-x64-msys2", b.join("redis").join("redis-8.10.3"),
                "https://github.com/redis-windows/redis-windows/releases/download/8.10.3/Redis-8.10.3-Windows-x64-msys2.zip")
        },
        // sha256 do SHASUMS256.txt da mesma pasta do nodejs.org
        Pkg {
            sha256: Some("e2edda75bfb089654705cf65a13b58933bfd5f57148e8ebda916f58a2474f1f7".into()),
            ..pkg("node", "Node.js 26.13.1 LTS", 41, "node.exe", "node-v26.13.1-win-x64", b.join("nodejs").join("node-v26.13.1-win-x64"),
                "https://nodejs.org/dist/v26.13.1/node-v26.13.1-win-x64.zip")
        },
        // PortableGit: um 7-Zip autoextraível que o tar do Windows não abre ("Lzma library error"); o install_pkg roda o
        // próprio exe, só depois de conferir o sha256 publicado na release.
        Pkg {
            sha256: Some("9dd04a608ceb5f6ab32a73709e0ecb159d211da71b697c45ff81f6dd0c6b49c7".into()),
            ..pkg("git", "Git 2.56.1 (portátil, com o Git Bash)", 60, "cmd/git.exe", "", b.join("git"),
                "https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.1/PortableGit-2.56.1-64-bit.7z.exe")
        },
        // O .nupkg é um zip; a instalação fica em tools\ (docs.python.org, "The nuget.org packages").
        pkg("python", "Python 3.14.10", 16, "python.exe", "tools", b.join("python").join("python-3.14.10"),
            "https://api.nuget.org/v3-flatcontainer/python/3.14.10/python.3.14.10.nupkg"),
        Pkg {
            sha256: Some("e99400532e25cd3b65cb7b6688df93c9296a689f01bb0a4471869a3cbbac83ba".into()),
            ..pkg("pie", "PIE 1.6.1 (extensões do PHP; roda com PHP 8.1+)", 9, "pie.phar", "", b.join("pie"),
                "https://github.com/php/pie/releases/download/1.6.1/pie.phar")
        },
        // o link "stable" do ngrok sempre traz a versão mais nova, sem sha publicado; a conta entra com
        // `ngrok config add-authtoken <token>` no terminal
        pkg("ngrok", "ngrok (versão estável)", 12, "ngrok.exe", "", b.join("ngrok"),
            "https://bin.equinox.io/c/bNyj1mQVY4c/ngrok-v3-stable-windows-amd64.zip"),
        Pkg {
            sha256: Some("cfb3accdf0f90d4e56a51f6b82eeaf96b6c9f8f7cd9f58e5c996ff1f515d19c6".into()),
            ..pkg("cmder", "Cmder 1.3.26 (mini)", 13, "Cmder.exe", "", b.join("cmder"),
                "https://github.com/cmderdev/cmder/releases/download/v1.3.26/cmder_mini.zip")
        },
        // cliente web de banco num arquivo só, servido em localhost/adminer (apache::conf_adminer, nginx)
        Pkg {
            sha256: Some("a9aed04e4e68c4e46283804a69ee70cad4fbf23203b46470b760868b2fd9bd76".into()),
            ..pkg("adminer", "Adminer 6.3.1 (banco pelo navegador, em localhost/adminer; roda com PHP 7.4+)", 1, "index.php", "", b.join("adminer"),
                "https://github.com/vrana/adminer/releases/download/v6.3.1/adminer-6.3.1.php")
        },
        // O Memcached não publica build para Windows: este é o do projeto jefyt/memcached-windows (o código oficial
        // compilado com MinGW). Como o Redis, o download só vale se bater com o sha256 publicado na release.
        Pkg {
            sha256: Some("48ec62cef718f0d73698414b783c0e4a69821013553ca00afe0eed324eb5994b".into()),
            ..pkg("memcached", "Memcached 1.6.8", 4, "memcached.exe", "memcached-1.6.8-win64-mingw/bin", b.join("memcached").join("memcached-1.6.8"),
                "https://github.com/jefyt/memcached-windows/releases/download/1.6.8_mingw_libressl/memcached-1.6.8-win64-mingw.zip")
        },
    ];
    // Extensão do PHP ativo (build oficial do PECL, PHP 7.2 ao 8.5, sem sha publicado). Muda junto com o PHP.
    if let Some(alvo) = xdebug::alvo(&c.php).filter(|_| dbtools::versao_numeros(&c.php).is_some_and(|v| v >= (7, 2))) {
        v.push(pkg("memcached-ext", &format!("Extensão memcached do PHP ativo ({alvo})"), 1, "ext/php_memcached.dll", "",
            b.join("php").join(&c.php),
            &format!("https://downloads.php.net/~windows/pecl/releases/memcached/3.4.0/php_memcached-3.4.0-{alvo}-x64.zip")));
    }
    v
}

pub fn python_dir(c: &Cfg) -> Option<PathBuf> {
    ferramenta_dir(c, "python", &c.python, "python.exe")
}

#[derive(Serialize)]
pub struct Comp {
    id: &'static str,
    label: String,
    mb: u32,
    installed: bool,
}

#[tauri::command(async)]
pub fn components(st: State<App>) -> Vec<Comp> {
    let c = load_cfg(&st.home);
    pkgs(&c)
        .into_iter()
        .map(|p| Comp { installed: pkg_installed(&c, &p), id: p.id, label: p.label, mb: p.mb })
        .collect()
}

// Mailpit, Redis e Memcached também valem em bin\<nome>\<versão>\ (uma pasta por versão, ou o zip que traz uma pasta dentro);
// Node e Python, qualquer versão na pasta deles; o Cmder, onde o terminal já o procura.
fn pkg_installed(c: &Cfg, p: &Pkg) -> bool {
    match p.id {
        "mailpit" => mailpit_exe(c).is_some(),
        "postgres" => postgres_exe(c).is_some(),
        "redis" => redis_exe(c).is_some(),
        "memcached" => memcached_exe(c).is_some(),
        "node" => node_dir(c).is_some_and(|d| d.join("node.exe").is_file()),
        "python" => python_dir(c).is_some(),
        "cmder" => exe_opcional(c, "cmder", "Cmder.exe").is_some(),
        _ => p.dir.join(p.check).exists(),
    }
}

// O MariaDB do Elefante usa root sem senha, e o Adminer 6 não entra sem senha. O plugin oficial Adminer\Password
// (lido do adminer-plugins.php ao lado) confere a senha "elefante" e conecta no banco sem senha. O hash é o
// password_hash('elefante', PASSWORD_DEFAULT), feito uma vez: calcular a cada requisição custaria uns 100 ms.
const ADMINER_PLUGINS: &str = r"<?php
// Gerado pelo Elefante: entre com o usuário root e a senha elefante. O /adminer só abre desta máquina.
return array(new Adminer\Password('$2y$12$baVx8AHeRlwd2.XI6VtoaOHflCMY0rKlbpCLkul9qpy5X6./B.kdq'));
";

const CURL: &str = "C:\\Windows\\System32\\curl.exe"; // curl.exe e tar.exe vêm com o Windows 10+
// Desiste de conexão que não abre (20 s) ou que fica parada (menos de 1 KB/s por 60 s). Sem tempo total: numa internet
// lenta, um pacote grande pode levar muitos minutos e terminar bem.
const SEM_TRAVAR: [&str; 6] = ["--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "60"];

pub fn baixar(c: &Cfg, args: &[&str], pasta: &Path) -> Result<(), String> {
    run(c, CURL, &[&SEM_TRAVAR[..], args].concat(), pasta)
}

// Baixa ao lado e só renomeia no fim: um download interrompido nunca fica com o nome do arquivo pronto.
pub fn baixar_para(c: &Cfg, url: &str, destino: &Path) -> Result<(), String> {
    let pasta = destino.parent().ok_or("Destino sem pasta.")?;
    let parcial = pasta.join(format!("{}.parcial", destino.file_name().unwrap_or_default().to_string_lossy()));
    let r = baixar(c, &["-fL", "-o", &parcial.to_string_lossy(), url], pasta).and_then(|()| fs::rename(&parcial, destino).map_err(|e| e.to_string()));
    if r.is_err() {
        let _ = fs::remove_file(&parcial);
    }
    r
}

const TAR: &str = "C:\\Windows\\System32\\tar.exe";

// OPcache em dev: acelera sem esconder mudança (revalidate_freq=0 confere o arquivo a cada requisição).
// A partir do PHP 8.5 ele já vem embutido, e a linha zend_extension daria aviso ao iniciar.
fn opcache_ini(pasta_php: &str) -> String {
    let carrega = if dbtools::versao_numeros(pasta_php).is_some_and(|v| v >= (8, 5)) { "" } else { "zend_extension=opcache\n" };
    format!("{carrega}opcache.enable=1\nopcache.validate_timestamps=1\nopcache.revalidate_freq=0\n")
}

// O Mailpit do sendmail_path. Sem ele instalado ainda, a pasta em que o Elefante vai instalar.
fn mailpit_do_ini(c: &Cfg) -> PathBuf {
    mailpit_exe(c).or_else(|| pkgs(c).into_iter().find(|p| p.id == "mailpit").map(|p| p.dir.join(p.check))).unwrap_or_default()
}

// Grava em `onde` (a pasta ainda de fora da bin\php) o php.ini do PHP que vai ficar em `php`.
fn php_ini(home: &Path, c: &Cfg, onde: &Path, php: &Path) -> Result<(), String> {
    let sess = home.join("php-sessions");
    fs::create_dir_all(&sess).map_err(|e| e.to_string())?;
    let ca = onde.join("cacert.pem");
    let certo = primeira_palavra(&baixar_texto("https://curl.se/ca/cacert.pem.sha256", "lista de certificados")?);
    baixar_para(c, "https://curl.se/ca/cacert.pem", &ca)?;
    if certo.is_none() || sha256_de(&ca) != certo {
        let _ = fs::remove_file(&ca);
        return Err(baixado_diferente("lista de certificados do PHP"));
    }
    let exts: String = [
        "curl", "exif", "fileinfo", "gd", "intl", "mbstring", "mysqli", "openssl", "pdo_mysql", "pdo_sqlite", "sodium", "sqlite3", "zip",
    ]
    .iter()
    .map(|e| format!("extension={e}\n"))
    .collect();
    let pasta = php.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let ini = format!(
        "[PHP]\nextension_dir=\"{php}/ext\"\nmemory_limit=512M\nmax_execution_time=120\nupload_max_filesize=64M\npost_max_size=64M\n\
display_errors=On\nerror_reporting=E_ALL\nlog_errors=On\nerror_log=\"{logs}/php_errors.log\"\ndate.timezone=America/Sao_Paulo\n\
session.save_path=\"{sess}\"\ncurl.cainfo=\"{ca}\"\nopenssl.cafile=\"{ca}\"\nsendmail_path=\"{mail} sendmail\"\n{exts}{opcache}",
        opcache = opcache_ini(&pasta),
        php = fwd(php),
        logs = fwd(&home.join("logs")),
        sess = fwd(&sess),
        ca = fwd(&php.join("cacert.pem")),
        // e-mails do mail() vão pro Mailpit (SMTP 1025)
        mail = fwd(&mailpit_do_ini(c)),
    );
    fs::write(onde.join("php.ini"), ini).map_err(|e| e.to_string())
}

fn baixado_diferente(nome: &str) -> String {
    format!("O download de {nome} chegou diferente do que o site publica, e foi descartado. Baixe de novo; a causa costuma ser uma conexão instável.")
}

fn primeira_palavra(txt: &str) -> Option<String> {
    txt.split_whitespace().next().filter(|h| h.len() == 64).map(str::to_ascii_lowercase)
}

// O arquivo é o que a fonte publica? O sha256 vem fixo no pacote ou é lido na hora: o Composer é sempre o último, e o
// NuGet publica o do Python em SHA512. O ngrok muda sem número de versão no endereço: vale a assinatura do exe, depois
// de extrair (assinado_por).
fn conferir(p: &Pkg, file: &Path) -> Result<(), String> {
    let certo = match (&p.sha256, p.id) {
        (Some(h), _) => sha256_de(file).as_deref() == Some(h.to_ascii_lowercase().as_str()),
        (None, "composer") => {
            let h = primeira_palavra(&baixar_texto(&format!("{}.sha256sum", p.url), "Composer")?);
            h.is_some() && sha256_de(file) == h
        }
        (None, "python" | "python-versao") => hash_de(file, "SHA512").map(|h| firewall::b64(&bytes_do_hex(&h))) == Some(sha512_do_nuget(&p.url)?),
        _ => true,
    };
    if certo { Ok(()) } else { Err(baixado_diferente(&p.label)) }
}

pub fn bytes_do_hex(h: &str) -> Vec<u8> {
    (0..h.len() / 2).filter_map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()).collect()
}

// .../python/3.14.10/python.3.14.10.nupkg -> o SHA512 (base64) do catálogo do NuGet
fn sha512_do_nuget(url: &str) -> Result<String, String> {
    let ver = url.rsplit('/').nth(1).unwrap_or_default();
    let ler = |u: &str| serde_json::from_str::<serde_json::Value>(&baixar_texto(u, "Python")?).map_err(|_| LISTA_ESTRANHA.to_string());
    let ficha = ler(&format!("https://api.nuget.org/v3/registration5-semver1/python/{ver}.json"))?;
    let catalogo = ficha["catalogEntry"].as_str().filter(|u| u.starts_with("https://api.nuget.org/")).ok_or(LISTA_ESTRANHA)?;
    let v = ler(catalogo)?;
    v["packageHash"].as_str().filter(|_| v["packageHashAlgorithm"] == "SHA512").map(String::from).ok_or(LISTA_ESTRANHA.into())
}

fn assinado_por(exe: &Path, dono: &str) -> bool {
    let q = format!("$s=Get-AuthenticodeSignature -LiteralPath {}; if ($s.Status -eq 'Valid') {{ $s.SignerCertificate.Subject }}", firewall::ps_str(&win_path(exe)));
    firewall::ps(&q).is_ok_and(|s| s.contains(dono))
}

// Um download por vez: o 2º pedido espera o 1º terminar. A limpeza de temporários também olha daqui.
pub static BAIXANDO: Mutex<()> = Mutex::new(());

fn install_pkg(st: &App, c: &Cfg, p: &Pkg) -> Result<(), String> {
    let _t = BAIXANDO.lock().unwrap_or_else(|e| e.into_inner());
    if pkg_installed(c, p) {
        return Ok(());
    }
    let phar = p.url.ends_with(".phar") || p.id == "adminer"; // Composer, PIE e Adminer: um arquivo só, sem extrair
    let ext = p.id == "memcached-ext"; // vai para dentro da pasta do PHP, que já existe
    if p.dir.exists() && !phar && !ext && fs::read_dir(&p.dir).map(|mut d| d.next().is_some()).unwrap_or(false) {
        return Err(format!("A pasta {} já existe e está incompleta. Apague ou renomeie e tente de novo.", fwd(&p.dir)));
    }
    let dl = st.home.join("tmp").join("componente"); // só dele: a tmp também guarda a importação de uma pasta antiga
    let _ = fs::remove_dir_all(&dl);
    fs::create_dir_all(&dl).map_err(|e| e.to_string())?;
    let file = dl.join(p.url.rsplit('/').next().unwrap_or("download"));
    baixar(c, &["-fL", "-A", "Mozilla/5.0", "-o", &file.to_string_lossy(), &p.url], &dl)?;
    if let Err(e) = conferir(p, &file) {
        let _ = fs::remove_dir_all(&dl);
        return Err(e);
    }

    if p.id == "adminer" {
        fs::create_dir_all(&p.dir).map_err(|e| e.to_string())?;
        fs::write(p.dir.join("adminer-plugins.php"), ADMINER_PLUGINS).map_err(|e| e.to_string())?;
        fs::copy(&file, p.dir.join("index.php")).map_err(|e| e.to_string())?;
    } else if ext {
        let x = Path::new(&c.bin).join(".tmp-memcached-ext");
        let _ = fs::remove_dir_all(&x);
        fs::create_dir_all(&x).map_err(|e| e.to_string())?;
        run(c, TAR, &["-xf", &file.to_string_lossy(), "-C", &x.to_string_lossy()], &dl)?;
        instalar_extensao(&x, &p.dir, "memcached")?;
        let _ = fs::remove_dir_all(&x);
    } else if phar {
        fs::create_dir_all(&p.dir).map_err(|e| e.to_string())?;
        fs::copy(&file, p.dir.join(format!("{}.phar", p.id))).map_err(|e| e.to_string())?;
        // atalho p/ usar `composer` e `pie` no terminal do Elefante
        fs::write(p.dir.join(format!("{}.bat", p.id)), format!("@php \"%~dp0{}.phar\" %*\r\n", p.id)).map_err(|e| e.to_string())?;
    } else {
        // extrai ao lado do destino (mesmo disco) p/ o rename final nunca falhar
        let x = Path::new(&c.bin).join(format!(".tmp-{}", p.id));
        let _ = fs::remove_dir_all(&x);
        fs::create_dir_all(&x).map_err(|e| e.to_string())?;
        if p.id == "git" {
            run(c, &file.to_string_lossy(), &[&format!("-o{}", win_path(&x)), "-y"], &dl)?; // sha256 já conferido acima
        } else {
            run(c, TAR, &["-xf", &file.to_string_lossy(), "-C", &x.to_string_lossy()], &dl)?;
        }
        let src = if p.top.is_empty() { x.clone() } else { x.join(&p.top) };
        if p.id == "ngrok" && !assinado_por(&src.join(p.check), "O=\"Ngrok, Inc.\"") {
            let _ = fs::remove_dir_all(&x);
            return Err(baixado_diferente(&p.label));
        }
        if !src.is_dir() {
            return Err(format!("O zip de {} veio diferente do esperado (faltou a pasta '{}').", p.label, p.top));
        }
        // antes de ir para a bin: sem internet para os certificados, um PHP sem php.ini ficaria lá parecendo pronto
        if p.id == "php" {
            php_ini(&st.home, c, &src, &p.dir).inspect_err(|_| {
                let _ = fs::remove_dir_all(&x);
            })?;
        }
        if let Some(parent) = p.dir.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if p.dir.exists() {
            let _ = fs::remove_dir(&p.dir); // só remove se estiver vazia
        }
        fs::rename(&src, &p.dir).map_err(|e| format!("mover para {}: {e}", fwd(&p.dir)))?;
        let _ = fs::remove_dir_all(&x);
    }
    let _ = fs::remove_dir_all(&dl);
    if pkg_installed(c, p) {
        Ok(())
    } else {
        Err(format!("Instalou, mas não achei {} em {}", p.check, fwd(&p.dir)))
    }
}

// None = a pasta não tem php.ini. Um que existe e não abre é erro: seguir como vazio apagaria o que está nele.
fn ler_php_ini(php: &Path) -> Result<Option<String>, String> {
    let ini = php.join("php.ini");
    match fs::read_to_string(&ini) {
        Ok(txt) => Ok(Some(txt)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            Err(format!("O php.ini tem acentos fora do UTF-8 e ficou como estava. Abra-o no Bloco de Notas, salve com a codificação UTF-8 e tente de novo: {}", fwd(&ini)))
        }
        Err(e) => Err(format!("O php.ini deste PHP ficou sem abrir ({e}). Confira o arquivo {}.", fwd(&ini))),
    }
}

// php_<nome>.dll vai para ext\ e as outras DLLs (as bibliotecas que ela usa) ao lado do php.exe, onde o php e o
// php-cgi as acham sozinhos; o Apache as acha pelo PATH (path_do_apache). Por fim, liga no php.ini.
fn instalar_extensao(zip: &Path, php: &Path, nome: &str) -> Result<(), String> {
    let dll = format!("php_{nome}.dll");
    if !zip.join(&dll).is_file() {
        return Err(format!("O zip da extensão {nome} veio diferente do esperado (faltou o {dll}). Baixe de novo mais tarde."));
    }
    let txt = ler_php_ini(php)?.unwrap_or_default(); // antes das DLLs: com a dela na ext, a extensão já conta como instalada
    for e in fs::read_dir(zip).map_err(|e| e.to_string())?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if !n.to_ascii_lowercase().ends_with(".dll") {
            continue;
        }
        let destino = if n == dll { php.join("ext").join(&n) } else { php.join(&n) };
        fs::copy(e.path(), &destino).map_err(|err| format!("copiar {n}: {err}"))?;
    }
    fs::write(php.join("php.ini"), phpini::ligar_extensao(&txt, nome, true)).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn install_component(st: State<App>, id: String) -> Result<String, String> {
    let c = load_cfg(&st.home);
    let p = pkgs(&c).into_iter().find(|p| p.id == id).ok_or("Componente desconhecido.")?;
    install_pkg(&st, &c, &p)?;
    if p.id == "memcached-ext" {
        do_reload(&st)?; // o servidor web ligado só carrega a extensão nova ao reiniciar (como o Xdebug)
        return Ok(format!("{} instalada e ligada no php.ini.", p.label));
    }
    Ok(format!("{} instalado em {}", p.label, fwd(&p.dir)))
}

// ---- outras versões do PHP (lista oficial do windows.php.net, que traz o sha256 de cada zip) ----

const RELEASES: &str = "https://downloads.php.net/~windows/releases/";

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PhpDisponivel {
    pasta: String,
    versao: String,
    ts: bool, // thread safe: é a que tem o módulo do Apache
    tamanho: String,
    instalada: bool,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    sha256: String,
}

// A linha de 64 (SHA256) ou 128 (SHA512) dígitos hexadecimais na saída do certutil (o Windows antigo separa os bytes por espaço).
fn hash_do_certutil(txt: &str) -> Option<String> {
    txt.lines().map(|l| l.replace(' ', "").to_ascii_lowercase()).find(|l| matches!(l.len(), 64 | 128) && l.chars().all(|ch| ch.is_ascii_hexdigit()))
}

fn sha256_de(arquivo: &Path) -> Option<String> {
    hash_de(arquivo, "SHA256")
}

fn hash_de(arquivo: &Path, tipo: &str) -> Option<String> {
    let o = Command::new("certutil").arg("-hashfile").arg(arquivo).arg(tipo).creation_flags(NO_WINDOW).output().ok()?;
    hash_do_certutil(&String::from_utf8_lossy(&o.stdout))
}

// "php-8.4.27-1-Win32-vs17-x64" -> "php-8.4.27-Win32-vs17-x64". O -1 é só a revisão do pacote: sem ele, uma versão
// já instalada é reconhecida, e o nome da pasta segue o padrão das outras.
fn sem_revisao(nome: &str) -> String {
    let p: Vec<&str> = nome.split('-').collect();
    if p.len() > 2 && p[2].chars().all(|ch| ch.is_ascii_digit()) {
        [&p[..2], &p[3..]].concat().join("-")
    } else {
        nome.to_string()
    }
}

// Só x64. O nome do zip vira nome de pasta: nada fora de letras, números, - _ . (vem da internet).
fn ler_releases(json: &str, instaladas: &[String]) -> Result<Vec<PhpDisponivel>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| "A lista de versões veio diferente do esperado. Tente de novo mais tarde.".to_string())?;
    let mut lista = Vec::new();
    for rel in v.as_object().into_iter().flat_map(|o| o.values()) {
        let Some(versao) = rel["version"].as_str().and_then(|v| v.split('-').next()) else { continue };
        for (k, b) in rel.as_object().into_iter().flatten() {
            let ts = k.starts_with("ts-");
            if !(ts || k.starts_with("nts-")) || !k.ends_with("-x64") {
                continue;
            }
            let (Some(zip), Some(sha)) = (b["zip"]["path"].as_str(), b["zip"]["sha256"].as_str()) else { continue };
            let Some(pasta) = zip.strip_suffix(".zip").filter(|p| p.chars().all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch))).map(sem_revisao) else { continue };
            lista.push(PhpDisponivel {
                instalada: instaladas.contains(&pasta),
                pasta,
                versao: versao.to_string(),
                ts,
                tamanho: b["zip"]["size"].as_str().unwrap_or("").to_string(),
                url: format!("{RELEASES}{zip}"),
                sha256: sha.to_string(),
            });
        }
    }
    // mais nova primeiro; na mesma versão, a TS antes (é a que o Apache usa)
    lista.sort_by_key(|p| (std::cmp::Reverse(dbtools::versao_numeros(&p.versao)), !p.ts));
    Ok(lista)
}

fn releases(c: &Cfg) -> Result<Vec<PhpDisponivel>, String> {
    let url = format!("{RELEASES}releases.json");
    let o = Command::new(CURL).args(["-fsSL", "-m", "30", "-A", "Mozilla/5.0", &url]).creation_flags(NO_WINDOW).output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!("A lista de versões do PHP ficou sem carregar. Confira a internet e abra a lista de novo.\n{}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    ler_releases(&String::from_utf8_lossy(&o.stdout), &menu::versions(&Path::new(&c.bin).join("php")))
}

#[tauri::command(async)]
pub fn php_disponiveis(st: State<App>) -> Result<Vec<PhpDisponivel>, String> {
    releases(&load_cfg(&st.home))
}

// O endereço e o sha256 vêm de novo da lista oficial: da tela só vem o nome da versão escolhida.
#[tauri::command(async)]
pub fn php_instalar(st: State<App>, pasta: String) -> Result<String, String> {
    let c = load_cfg(&st.home);
    let alvo = releases(&c)?.into_iter().find(|p| p.pasta == pasta).ok_or("Essa versão saiu da lista. Abra a lista de novo e escolha outra.")?;
    let p = instalar_php(&st, &c, alvo)?;
    Ok(format!("{} instalado em {}. Escolha a versão no Painel para usar.", p.label, fwd(&p.dir)))
}

fn instalar_php(st: &App, c: &Cfg, alvo: PhpDisponivel) -> Result<Pkg, String> {
    let p = Pkg {
        id: "php",
        label: format!("PHP {}", alvo.versao),
        url: alvo.url,
        sha256: Some(alvo.sha256),
        mb: 0,
        dir: Path::new(&c.bin).join("php").join(&alvo.pasta),
        check: "php-cgi.exe", // a NTS não tem o módulo do Apache
        top: String::new(),
    };
    install_pkg(st, c, &p)?;
    Ok(p)
}

// ---- outras versões do Node (nodejs.org/dist/index.json) e do Python (pacote oficial no NuGet) ----

#[derive(Serialize, Debug, PartialEq)]
pub struct VersaoDisponivel {
    pasta: String,
    rotulo: String,
    instalada: bool,
}

const LISTA_ESTRANHA: &str = "A lista de versões veio diferente do esperado. Tente de novo mais tarde.";

fn baixar_texto(url: &str, nome: &str) -> Result<String, String> {
    let o = Command::new(CURL).args(["-fsSL", "-m", "30", "-A", "Mozilla/5.0", url]).creation_flags(NO_WINDOW).output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!("A lista de versões do {nome} ficou sem carregar. Confira a internet e abra a lista de novo.\n{}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

// O index.json vem da mais nova para a mais antiga: entra a mais nova de todas (Current) e a mais nova de cada linha
// LTS, só as que têm o zip do Windows x64. A versão vira nome de pasta: só "v", números e pontos.
fn ler_node(json: &str, instaladas: &[String]) -> Result<Vec<VersaoDisponivel>, String> {
    let v: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|_| LISTA_ESTRANHA.to_string())?;
    let mut vistas = HashSet::new();
    let mut lista = Vec::new();
    for r in &v {
        let Some(ver) = r["version"].as_str().filter(|s| s.len() > 1 && s.starts_with('v') && s[1..].chars().all(|ch| ch.is_ascii_digit() || ch == '.')) else { continue };
        if !r["files"].as_array().is_some_and(|f| f.iter().any(|x| x == "win-x64-zip")) {
            continue;
        }
        let lts = r["lts"].as_str();
        let linha_nova = vistas.insert(ver[1..].split('.').next().unwrap_or("").to_string());
        if !linha_nova || (lts.is_none() && !lista.is_empty()) {
            continue;
        }
        let pasta = format!("node-{ver}-win-x64");
        let tipo = lts.map_or_else(|| "Current".to_string(), |n| format!("LTS {n}"));
        lista.push(VersaoDisponivel { instalada: instaladas.contains(&pasta), rotulo: format!("{ver} · {tipo}"), pasta });
    }
    lista.truncate(6);
    Ok(lista)
}

// A mais nova de cada 3.x a partir do 3.9, sem as de teste (a, b, rc). Pasta python-<versão>, como o componente.
fn ler_python(json: &str, instaladas: &[String]) -> Result<Vec<VersaoDisponivel>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| LISTA_ESTRANHA.to_string())?;
    let mut melhores: BTreeMap<u32, u32> = BTreeMap::new(); // 3.<menor> -> maior patch
    for s in v["versions"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
        let n: Vec<u32> = s.split('.').map(str::parse).collect::<Result<_, _>>().unwrap_or_default();
        if let [3, menor, patch] = n[..] {
            if menor >= 9 {
                let p = melhores.entry(menor).or_insert(patch);
                *p = (*p).max(patch);
            }
        }
    }
    Ok(melhores
        .into_iter()
        .rev()
        .map(|(menor, patch)| {
            let pasta = format!("python-3.{menor}.{patch}");
            VersaoDisponivel { instalada: instaladas.contains(&pasta), rotulo: format!("Python 3.{menor}.{patch}"), pasta }
        })
        .collect())
}

fn disponiveis(c: &Cfg, qual: &str) -> Result<Vec<VersaoDisponivel>, String> {
    let b = Path::new(&c.bin);
    match qual {
        "node" => ler_node(&baixar_texto("https://nodejs.org/dist/index.json", "Node.js")?, &menu::versions(&b.join("nodejs"))),
        "python" => ler_python(&baixar_texto("https://api.nuget.org/v3-flatcontainer/python/index.json", "Python")?, &menu::versions(&b.join("python"))),
        _ => Err("Ferramenta desconhecida.".into()),
    }
}

#[tauri::command(async)]
pub fn versoes_disponiveis(st: State<App>, qual: String) -> Result<Vec<VersaoDisponivel>, String> {
    disponiveis(&load_cfg(&st.home), &qual)
}

// O que baixar para a pasta de uma versão. O Node confere o sha256 do SHASUMS256.txt da versão e o MariaDB o da API
// de downloads; o pacote do Python não publica um (como o componente Python).
fn pacote(c: &Cfg, qual: &str, pasta: &str) -> Result<Pkg, String> {
    let b = Path::new(&c.bin);
    match qual {
        "node" => {
            let ver = pasta.trim_start_matches("node-").trim_end_matches("-win-x64");
            let zip = format!("{pasta}.zip");
            let somas = baixar_texto(&format!("https://nodejs.org/dist/{ver}/SHASUMS256.txt"), "Node.js")?;
            let sha = somas
                .lines()
                .find_map(|l| match l.split_whitespace().collect::<Vec<_>>()[..] {
                    [h, f] if f == zip && h.len() == 64 => Some(h.to_string()),
                    _ => None,
                })
                .ok_or("A lista de conferência do Node.js veio sem essa versão. Tente de novo mais tarde.")?;
            Ok(Pkg { id: "node-versao", label: format!("Node.js {ver}"), url: format!("https://nodejs.org/dist/{ver}/{zip}"), sha256: Some(sha), mb: 0, dir: b.join("nodejs").join(pasta), check: "node.exe", top: pasta.to_string() })
        }
        "python" => {
            let ver = pasta.trim_start_matches("python-");
            Ok(Pkg {
                id: "python-versao",
                label: format!("Python {ver}"),
                url: format!("https://api.nuget.org/v3-flatcontainer/python/{ver}/python.{ver}.nupkg"),
                sha256: None,
                mb: 0,
                dir: b.join("python").join(pasta),
                check: "python.exe",
                top: "tools".into(),
            })
        }
        "mysql" => {
            let (x, y, z) = tres_numeros(pasta).ok_or(LISTA_ESTRANHA)?;
            let ver = format!("{x}.{y}.{z}");
            let sha = ler_mariadb(&baixar_texto(&format!("https://downloads.mariadb.org/rest-api/mariadb/{x}.{y}/"), "MariaDB")?)?
                .into_iter()
                .find(|(n, _)| *n == (x, y, z))
                .map(|(_, s)| s)
                .ok_or("A lista do MariaDB veio sem essa versão. Tente de novo mais tarde.")?;
            Ok(Pkg {
                id: "mysql-versao",
                label: format!("MariaDB {ver}"),
                url: format!("https://archive.mariadb.org/mariadb-{ver}/winx64-packages/mariadb-{ver}-winx64.zip"),
                sha256: Some(sha),
                mb: 0,
                dir: b.join("mysql").join(pasta),
                check: "bin/mysqld.exe",
                top: pasta.to_string(),
            })
        }
        _ => Err("Componente desconhecido.".into()),
    }
}

// O endereço sai de novo da lista oficial: da tela só vem a pasta escolhida.
#[tauri::command(async)]
pub fn versao_instalar(st: State<App>, qual: String, pasta: String) -> Result<String, String> {
    let c = load_cfg(&st.home);
    disponiveis(&c, &qual)?.into_iter().find(|v| v.pasta == pasta).ok_or("Essa versão saiu da lista. Abra a lista de novo e escolha outra.")?;
    let p = pacote(&c, &qual, &pasta)?;
    install_pkg(&st, &c, &p)?;
    Ok(format!("{} instalado. Escolha a versão no Painel para usar.", p.label))
}

// ---- versão nova da linha em uso: Node (mesma maior), Python e MariaDB (mesma maior.menor), como a correção do PHP ----

#[derive(Serialize)]
pub struct Atualizacao {
    qual: &'static str, // node | python | mysql ou um dos DO_APP
    nome: &'static str,
    de: String,
    para: String,
    instalada: bool, // já baixada antes: o clique só troca
    aviso: &'static str,
    #[serde(skip)]
    pasta: String,
}

// Primeiro "x.y.z" do nome: "node-v24.10.0-win-x64" -> (24, 10, 0), "mariadb-10.6.28-winx64" -> (10, 6, 28).
fn tres_numeros(nome: &str) -> Option<Versao> {
    nome.split(|ch: char| !(ch.is_ascii_digit() || ch == '.')).find_map(|p| {
        let mut n = p.split('.').map(|x| x.parse().ok());
        let v = (n.next()??, n.next()??, n.next()??);
        n.next().is_none().then_some(v)
    })
}

type Versao = (u32, u32, u32);

// A mais nova da mesma linha, se for mais nova que a atual. Node: mesma maior (a LTS segue na linha); Python e
// MariaDB: mesma maior.menor (trocar de série do MariaDB pede atualizar os dados, fora daqui).
fn nova_da_linha(qual: &str, atual: Versao, candidatas: impl IntoIterator<Item = Versao>) -> Option<Versao> {
    candidatas.into_iter().filter(|x| x.0 == atual.0 && (qual == "node" || x.1 == atual.1) && *x > atual).max()
}

// Versões de uma série do MariaDB (API de downloads), com o sha256 do zip do Windows x64.
fn ler_mariadb(json: &str) -> Result<Vec<(Versao, String)>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| LISTA_ESTRANHA.to_string())?;
    Ok(v["releases"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(ver, _)| ver.chars().all(|ch| ch.is_ascii_digit() || ch == '.'))
        .filter_map(|(ver, r)| {
            let zip = format!("mariadb-{ver}-winx64.zip");
            let sha = r["files"].as_array()?.iter().find(|f| f["file_name"] == zip.as_str())?["checksum"]["sha256sum"].as_str()?;
            Some((tres_numeros(ver)?, sha.to_string()))
        })
        .collect())
}

fn atualizacao_de(c: &Cfg, qual: &'static str) -> Result<Option<Atualizacao>, String> {
    let b = Path::new(&c.bin);
    let (nome, atual) = match qual {
        "node" => ("Node.js", nome_da_pasta(node_dir(c))),
        "python" => ("Python", nome_da_pasta(python_dir(c))),
        // só o MariaDB: uma pasta mysql-5.5 casaria com a série 5.5 do MariaDB
        _ => ("MariaDB", Some(c.mysql.clone()).filter(|m| m.starts_with("mariadb-") && b.join("mysql").join(m).join("bin/mysqld.exe").is_file()).unwrap_or_default()),
    };
    let Some(v) = tres_numeros(&atual) else { return Ok(None) };
    let candidatas: Vec<Versao> = if qual == "mysql" {
        ler_mariadb(&baixar_texto(&format!("https://downloads.mariadb.org/rest-api/mariadb/{}.{}/", v.0, v.1), "MariaDB")?)?.into_iter().map(|(n, _)| n).collect()
    } else {
        disponiveis(c, qual)?.iter().filter_map(|d| tres_numeros(&d.pasta)).collect()
    };
    let Some((x, y, z)) = nova_da_linha(qual, v, candidatas) else { return Ok(None) };
    let pasta = match qual {
        "node" => format!("node-v{x}.{y}.{z}-win-x64"),
        "python" => format!("python-{x}.{y}.{z}"),
        _ => format!("mariadb-{x}.{y}.{z}-winx64"),
    };
    let instalada = if qual == "mysql" { b.join("mysql").join(&pasta).join("bin/mysqld.exe").is_file() } else { versoes_de(c, qual).contains(&pasta) };
    Ok(Some(Atualizacao { qual, nome, de: format!("{}.{}.{}", v.0, v.1, v.2), para: format!("{x}.{y}.{z}"), instalada, aviso: if qual == "mysql" { "Se estiver ligado, o MariaDB reinicia; os bancos ficam como estão." } else { "" }, pasta }))
}

// ---- os que não têm lista de versões para consultar: vale a versão que este Elefante oferece em Componentes ----

const DO_APP: [&str; 5] = ["apache", "nginx", "redis", "memcached", "mailpit"];

// "redis-x64-5.0.14.1" -> [5, 0, 14, 1]; "Mailpit 1.31.5" -> [1, 31, 5]; sem número, vazio
pub fn versao_da_pasta(nome: &str) -> Vec<u32> {
    nome.split(|ch: char| !(ch.is_ascii_digit() || ch == '.'))
        .find(|p| p.contains('.') && p.starts_with(|ch: char| ch.is_ascii_digit()))
        .map(|p| p.split('.').filter_map(|n| n.parse().ok()).collect())
        .unwrap_or_default()
}

fn pasta_em_uso(c: &Cfg, qual: &str) -> Option<String> {
    let b = Path::new(&c.bin);
    match qual {
        // o Apache VC11 é o que carrega o módulo do PHP 5.6: trocar tiraria o módulo dele
        "apache" => Some(c.apache.clone()).filter(|v| b.join("apache").join(v).join("bin/httpd.exe").is_file() && !apache::vc11(&b.join("apache").join(v).join("bin/libhttpd.dll"))),
        "nginx" => Some(c.nginx.clone()).filter(|v| b.join("nginx").join(v).join("nginx.exe").is_file()),
        "redis" => redis_exe(c).map(|p| nome_da_pasta(p.parent().map(Path::to_path_buf))),
        "memcached" => memcached_exe(c).map(|p| nome_da_pasta(p.parent().map(Path::to_path_buf))),
        _ => mailpit_exe(c).map(|p| nome_da_pasta(p.parent().map(Path::to_path_buf))),
    }
}

// A versão nova numa pasta própria, ao lado da que está em uso.
fn pacote_do_app(c: &Cfg, qual: &'static str) -> Option<Pkg> {
    let mut p = pkgs(c).into_iter().find(|p| p.id == qual)?;
    let ver = versao_da_pasta(&p.label).iter().map(u32::to_string).collect::<Vec<_>>().join(".");
    let pasta = if qual == "apache" { format!("httpd-{ver}-VS17") } else { format!("{qual}-{ver}") };
    p.dir = Path::new(&c.bin).join(qual).join(pasta);
    p.id = "do-app"; // instala mesmo com a versão antiga no lugar
    Some(p)
}

fn atualizacao_do_app(c: &Cfg, qual: &'static str) -> Option<Atualizacao> {
    let de = versao_da_pasta(&pasta_em_uso(c, qual)?);
    let p = pacote_do_app(c, qual)?;
    let para = versao_da_pasta(&p.label);
    let texto = |v: &[u32]| v.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
    (!de.is_empty() && de < para).then(|| Atualizacao {
        qual,
        nome: extras::nome_do_servico(qual),
        de: texto(&de),
        para: texto(&para),
        instalada: p.dir.join(p.check).is_file(),
        aviso: if qual == "redis" { "Se estiver ligado, ele reinicia. Uma cópia dos dados fica em redis-data." } else { "Se estiver ligado, ele reinicia." },
        pasta: nome_da_pasta(Some(p.dir)),
    })
}

// Ligado, o serviço para e volta na versão nova. Se ela não subir, sai da bin (ou da config) e a anterior volta.
fn trocar_do_app(st: &App, qual: &str, pasta: &str, baixada_agora: bool) -> Result<(), String> {
    let nova = Path::new(&load_cfg(&st.home).bin).join(qual).join(pasta);
    let ligado = running(st, qual);
    if ligado {
        do_stop(st, qual);
    }
    let dump = st.home.join("redis-data/dump.rdb");
    let copia = dump.with_file_name(format!("dump-antes-da-{pasta}.rdb")); // o Redis antigo não lê o arquivo do novo
    if qual == "redis" && dump.is_file() {
        fs::copy(&dump, &copia).map_err(|e| format!("Os dados do Redis ficaram sem cópia, e a versão continua a mesma. Tente de novo.\n{e}"))?;
    }
    let por_na_config = |pasta: &str| -> Result<String, String> {
        let mut c = load_cfg(&st.home);
        let campo = match qual { "apache" => &mut c.apache, "nginx" => &mut c.nginx, _ => return Ok(String::new()) };
        let antiga = std::mem::replace(campo, pasta.to_string());
        save_cfg(&st.home, &c)?;
        Ok(antiga)
    };
    let antiga = por_na_config(pasta)?;
    if !ligado {
        return Ok(());
    }
    if let Err(e) = do_start(st, qual) {
        por_na_config(&antiga)?;
        if baixada_agora {
            let _ = fs::remove_dir_all(&nova);
        }
        if copia.is_file() {
            let _ = fs::copy(&copia, &dump);
        }
        let _ = do_start(st, qual);
        return Err(format!("A versão nova ficou sem iniciar, e o Elefante voltou para a anterior. O motivo costuma estar no fim do log:\n{e}"));
    }
    Ok(())
}

// Sem internet, a lista fica vazia (a tela some com o aviso).
#[tauri::command(async)]
pub fn atualizacoes(st: State<App>) -> Vec<Atualizacao> {
    let c = load_cfg(&st.home);
    let da_fonte = ["node", "python", "mysql"].into_iter().filter_map(|q| atualizacao_de(&c, q).ok().flatten());
    da_fonte.chain(DO_APP.into_iter().filter_map(|q| atualizacao_do_app(&c, q))).collect()
}

// Mesma série (10.6.x): a pasta de dados serve nas duas. Ligado, o MariaDB para, troca e liga de novo; se o novo não
// subir, volta para o anterior.
fn trocar_mariadb(st: &App, pasta: &str) -> Result<(), String> {
    let ligado = running(st, "mysql");
    if ligado {
        do_stop(st, "mysql");
    }
    // lida depois da parada, que leva segundos: o que mudou nesse meio tempo (o Node ativo, por exemplo) fica
    let mut c = load_cfg(&st.home);
    let antiga = std::mem::replace(&mut c.mysql, pasta.to_string());
    save_cfg(&st.home, &c)?;
    if ligado {
        if let Err(e) = do_start(st, "mysql") {
            c = load_cfg(&st.home);
            c.mysql = antiga;
            save_cfg(&st.home, &c)?;
            let _ = do_start(st, "mysql");
            return Err(format!("O MariaDB novo ficou sem iniciar, e o Elefante voltou para o anterior. O motivo costuma estar no fim do log:\n{e}"));
        }
    }
    Ok(())
}

#[tauri::command(async)]
pub fn atualizar(st: State<App>, qual: String) -> Result<String, String> {
    let c = load_cfg(&st.home);
    if let Some(q) = DO_APP.into_iter().find(|q| *q == qual) {
        let a = atualizacao_do_app(&c, q).ok_or("Já está na versão que este Elefante oferece. Nada a atualizar.")?;
        if !a.instalada {
            install_pkg(&st, &c, &pacote_do_app(&c, q).ok_or("Componente desconhecido.")?)?;
        }
        trocar_do_app(&st, q, &a.pasta, !a.instalada)?;
        return Ok(format!("{} atualizado de {} para {}. A versão anterior continua na pasta bin.", a.nome, a.de, a.para));
    }
    let q = ["node", "python", "mysql"].into_iter().find(|q| *q == qual).ok_or("Componente desconhecido.")?;
    let a = atualizacao_de(&c, q)?.ok_or("Já está na versão mais nova da linha em uso. Nada a atualizar.")?;
    if !a.instalada {
        install_pkg(&st, &c, &pacote(&c, q, &a.pasta)?)?;
    }
    let onde = if q == "mysql" {
        trocar_mariadb(&st, &a.pasta)?;
        "em Ajustes"
    } else {
        trocar_ferramenta(&st, q, &a.pasta)?;
        "no Painel"
    };
    Ok(format!("{} atualizado de {} para {}. A versão anterior continua instalada: dá para voltar {onde}.", a.nome, a.de, a.para))
}

// ---- correção (patch) do PHP ativo: 8.4.27 -> 8.4.28 ----

// "php-8.4.27-Win32-vs17-x64" -> ((8, 4, 27), "Win32-vs17-x64"). O resto (TS/NTS, compilador) diz qual PHP é.
fn versao_e_resto(pasta: &str) -> Option<(Versao, &str)> {
    let (v, resto) = pasta.strip_prefix("php-")?.split_once('-')?;
    let mut n = v.split('.').map(|x| x.parse().ok());
    Some(((n.next()??, n.next()??, n.next()??), resto))
}

// Da lista oficial, a versão que só sobe o patch da pasta ativa: mesmo maior.menor, mesmo TS/NTS e compilador.
fn patch_novo(atual: &str, lista: &[PhpDisponivel]) -> Option<PhpDisponivel> {
    let ((a, b, p), resto) = versao_e_resto(atual)?;
    lista
        .iter()
        .filter(|d| versao_e_resto(&d.pasta).is_some_and(|((x, y, q), r)| (x, y, r) == (a, b, resto) && q > p))
        .max_by_key(|d| versao_e_resto(&d.pasta).map(|(v, _)| v))
        .cloned()
}

// Leva para a pasta nova o php.ini da antiga (extensões, limites, Xdebug), com o nome da pasta trocado nos caminhos,
// e as DLLs que só a antiga tem, na ext (o Xdebug baixado) e ao lado do php.exe (as bibliotecas do memcached): mesmo ramo
// e mesmo TS, então a DLL serve nas duas.
fn levar_config(antiga: &Path, nova: &Path) -> Result<(), String> {
    let nome = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if let Some(ini) = ler_php_ini(antiga)? {
        fs::write(nova.join("php.ini"), ini.replace(&nome(antiga), &nome(nova))).map_err(|e| e.to_string())?;
    }
    let arquivos = |p: &Path| fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect::<Vec<_>>();
    let da_ext = arquivos(&antiga.join("ext")).into_iter().map(|a| (a, nova.join("ext")));
    let da_raiz = arquivos(antiga).into_iter().filter(|a| a.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll"))).map(|a| (a, nova.to_path_buf()));
    for (a, pasta) in da_ext.chain(da_raiz) {
        let destino = pasta.join(a.file_name().unwrap_or_default());
        if !destino.exists() {
            fs::copy(&a, &destino).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command(async)]
pub fn php_patch(st: State<App>) -> Result<Option<PhpDisponivel>, String> {
    let c = load_cfg(&st.home);
    Ok(patch_novo(&c.php, &releases(&c)?))
}

// Instala a correção, leva a configuração e só então troca: se algo falhar antes, o PHP ativo continua o mesmo.
#[tauri::command(async)]
pub fn php_atualizar_patch(st: State<App>) -> Result<String, String> {
    let c = load_cfg(&st.home);
    let alvo = patch_novo(&c.php, &releases(&c)?).ok_or("O PHP em uso já está na última correção. Nada a atualizar.")?;
    // já instalada antes, pela lista: o php.ini dela é seu e fica como está
    if !alvo.instalada {
        let nova = instalar_php(&st, &c, alvo.clone())?.dir;
        if let Err(e) = levar_config(&Path::new(&c.bin).join("php").join(&c.php), &nova) {
            let _ = fs::remove_dir_all(&nova);
            return Err(format!("A configuração do PHP ficou sem copiar para a versão nova, que foi descartada. O PHP em uso continua o mesmo; tente de novo.\n{e}"));
        }
    }
    phpini::trocar_php(&st, &c, &alvo.pasta)?;
    let antes = versao_e_resto(&c.php).map(|((a, b, p), _)| format!("{a}.{b}.{p}")).unwrap_or(c.php.clone());
    Ok(format!("PHP atualizado de {antes} para {}. A versão anterior continua no Painel, se precisar voltar.", alvo.versao))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_lista_a_current_e_a_mais_nova_de_cada_lts_com_zip_do_windows() {
        let json = r#"[
          {"version":"v27.1.0","files":["linux-x64","win-x64-zip"],"lts":false},
          {"version":"v27.0.0","files":["win-x64-zip"],"lts":false},
          {"version":"v26.13.1","files":["win-x64-zip"],"lts":"Kona"},
          {"version":"v26.13.0","files":["win-x64-zip"],"lts":"Kona"},
          {"version":"v25.9.0","files":["win-x64-zip"],"lts":false},
          {"version":"v24.11.0","files":["linux-x64"],"lts":"Krypton"},
          {"version":"v24.10.0","files":["win-x64-zip"],"lts":"Krypton"},
          {"version":"v../x","files":["win-x64-zip"],"lts":"Mal"}
        ]"#;
        let l = ler_node(json, &["node-v26.13.1-win-x64".into()]).unwrap();
        let p: Vec<(&str, &str, bool)> = l.iter().map(|v| (v.pasta.as_str(), v.rotulo.as_str(), v.instalada)).collect();
        assert_eq!(p, [
            ("node-v27.1.0-win-x64", "v27.1.0 · Current", false),
            ("node-v26.13.1-win-x64", "v26.13.1 · LTS Kona", true),
            ("node-v24.10.0-win-x64", "v24.10.0 · LTS Krypton", false),
        ]);
        assert!(ler_node("<html>", &[]).is_err());
    }

    #[test]
    fn download_interrompido_nao_parece_pronto() {
        let h = std::env::temp_dir().join(format!("elefante-teste-parcial-{}", std::process::id()));
        fs::create_dir_all(&h).unwrap();
        let (c, destino) = (Cfg::default(), h.join("x.dll"));
        fs::write(h.join("origem"), "inteiro").unwrap();
        // um servidor que promete 1000 bytes, manda 5, espera e fecha
        let (fechar, espera) = std::sync::mpsc::channel::<()>();
        let s = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let porta = s.local_addr().unwrap().port();
        thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = s.accept().unwrap();
            let _ = s.read(&mut [0; 4096]);
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nparte");
            let _ = espera.recv();
        });
        thread::scope(|s| {
            let t = s.spawn(|| baixar_para(&c, &format!("http://127.0.0.1:{porta}/x.dll"), &destino));
            let inicio = Instant::now();
            while !h.join("x.dll.parcial").exists() && inicio.elapsed() < Duration::from_secs(10) {
                thread::sleep(Duration::from_millis(50));
            }
            let no_meio = (h.join("x.dll.parcial").exists(), destino.exists());
            drop(fechar);
            assert!(t.join().unwrap().is_err());
            assert_eq!(no_meio, (true, false), "no meio do download, só o parcial existe");
        });
        assert_eq!(fs::read_dir(&h).unwrap().count(), 1, "só a origem: nem o destino nem o parcial");
        baixar_para(&c, &format!("file:///{}", fwd(&h.join("origem"))), &destino).unwrap();
        assert_eq!(fs::read_to_string(&destino).unwrap(), "inteiro");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn downloads_juntos_terminam_e_nao_apagam_a_pasta_tmp_dos_outros() {
        let h = std::env::temp_dir().join(format!("elefante-teste-downloads-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let dump = h.join("tmp/legacy-1/dumps/0-loja.sql"); // importação de uma pasta antiga em andamento
        fs::create_dir_all(dump.parent().unwrap()).unwrap();
        fs::write(&dump, "dump").unwrap();
        let st = App::new(h.clone());
        let c = Cfg { bin: fwd(&h.join("bin")), ..Cfg::default() };
        let trava = BAIXANDO.lock().unwrap(); // outro download em andamento
        let prontos = std::sync::Barrier::new(5);
        thread::scope(|s| {
            let pedidos = ["um", "dois", "tres", "quatro"]
                .map(|id| {
                    let origem = h.join(format!("{id}.phar"));
                    fs::write(&origem, id).unwrap();
                    let p = Pkg { id, label: id.into(), url: format!("file:///{}", fwd(&origem)), sha256: None, mb: 0, dir: h.join("bin").join(id), check: "", top: String::new() };
                    let (st, c, prontos) = (&st, &c, &prontos);
                    // `check` vazio = a própria pasta prova a instalação
                    s.spawn(move || {
                        prontos.wait();
                        install_pkg(st, c, &p).map(|()| fs::read_to_string(p.dir.join(format!("{id}.phar"))).unwrap())
                    })
                });
            prontos.wait(); // as quatro já estão rodando: sem a trava, um arquivo local termina bem antes disso
            thread::sleep(Duration::from_secs(1));
            assert!(!h.join("bin").exists(), "todos esperam o que está em andamento");
            drop(trava);
            let feitos = pedidos.map(|t| t.join().unwrap());
            assert_eq!(feitos, ["um", "dois", "tres", "quatro"].map(|x| Ok(x.to_string())));
        });
        assert_eq!(fs::read_to_string(&dump).unwrap(), "dump");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn versao_nova_so_da_mesma_linha() {
        assert_eq!(tres_numeros("node-v24.10.0-win-x64"), Some((24, 10, 0)));
        assert_eq!(tres_numeros("mariadb-10.6.28-winx64"), Some((10, 6, 28)));
        assert_eq!(tres_numeros("python-3.14.2"), Some((3, 14, 2)));
        assert_eq!(tres_numeros("node-sem-versao"), None);
        let lista = [(26, 14, 0), (24, 23, 0), (22, 23, 5)];
        assert_eq!(nova_da_linha("node", (24, 10, 0), lista), Some((24, 23, 0)), "o Node segue a linha 24, sem pular para a 26");
        assert_eq!(nova_da_linha("node", (24, 23, 0), lista), None, "já na mais nova");
        assert_eq!(nova_da_linha("python", (3, 13, 9), [(3, 14, 2), (3, 13, 11), (3, 13, 10)]), Some((3, 13, 11)), "o Python fica no 3.13");
        assert_eq!(nova_da_linha("mysql", (10, 6, 28), [(10, 6, 27), (10, 11, 9)]), None, "o MariaDB não troca de série sozinho");
    }

    #[test]
    fn mariadb_le_a_serie_com_o_sha256_do_zip_do_windows() {
        let json = r#"{"releases":{
          "10.6.29":{"files":[{"file_name":"mariadb-10.6.29.tar.gz","checksum":{"sha256sum":"x"}},{"file_name":"mariadb-10.6.29-winx64.zip","checksum":{"sha256sum":"abc"}}]},
          "10.6.28":{"files":[{"file_name":"mariadb-10.6.28-winx64.msi","checksum":{"sha256sum":"y"}}]},
          "10.6.x/../":{"files":[{"file_name":"mariadb-10.6.x/../-winx64.zip","checksum":{"sha256sum":"z"}}]}
        }}"#;
        assert_eq!(ler_mariadb(json).unwrap(), [((10, 6, 29), "abc".to_string())], "sem o zip do Windows, ou com nome estranho, fica de fora");
    }

    #[test]
    fn python_lista_a_mais_nova_de_cada_3x_sem_as_de_teste() {
        let json = r#"{"versions":["2.7.18","3.8.10","3.9.13","3.13.9","3.13.11","3.13.10","3.14.0-rc1","3.14.2","3.15.0a1"]}"#;
        let l = ler_python(json, &["python-3.13.11".into()]).unwrap();
        let p: Vec<(&str, bool)> = l.iter().map(|v| (v.pasta.as_str(), v.instalada)).collect();
        assert_eq!(p, [("python-3.14.2", false), ("python-3.13.11", true), ("python-3.9.13", false)]);
    }

    #[test]
    fn componentes_novos_reconhecem_o_que_ja_esta_na_bin() {
        let h = std::env::temp_dir().join(format!("elefante-teste-componentes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let c = Cfg { bin: fwd(&h), ..Cfg::default() };
        let lista = pkgs(&c);
        let p = |id: &str| lista.iter().find(|p| p.id == id).unwrap();
        let sem_hash_fixo: Vec<&str> = lista.iter().filter(|p| p.sha256.as_ref().is_none_or(|s| s.len() != 64)).map(|p| p.id).collect();
        // Composer e Python conferem na hora, e o ngrok pela assinatura; a extensão do PECL não tem hash publicado
        assert_eq!(sem_hash_fixo, ["composer", "python", "ngrok", "memcached-ext"]);
        assert!(["node", "git", "python", "pie", "ngrok", "cmder"].iter().all(|id| !pkg_installed(&c, p(id))));
        // versões que você copiou à mão (como as do pacote) contam como instaladas
        for f in ["nodejs/node-v24.0.0-win-x64/node.exe", "python/python-3.13/python.exe", "cmder/Cmder.exe", "git/cmd/git.exe", "pie/pie.phar", "ngrok/ngrok.exe"] {
            fs::create_dir_all(h.join(f).parent().unwrap()).unwrap();
            fs::write(h.join(f), "").unwrap();
        }
        assert!(["node", "git", "python", "pie", "ngrok", "cmder"].iter().all(|id| pkg_installed(&c, p(id))));
        let _ = fs::remove_dir_all(&h);
    }

    // Falhou ao montar o php.ini (o certificado não baixou, por exemplo): a pasta não fica na bin parecendo instalada.
    #[test]
    fn php_sem_o_php_ini_nao_fica_instalado() {
        let h = std::env::temp_dir().join(format!("elefante-teste-php-sem-ini-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        fs::create_dir_all(h.join("zip")).unwrap();
        fs::write(h.join("zip/php-cgi.exe"), "x").unwrap();
        let zip = h.join("php.zip");
        assert!(Command::new(TAR).args(["-a", "-cf", &zip.to_string_lossy(), "-C", &h.join("zip").to_string_lossy(), "php-cgi.exe"]).status().unwrap().success());
        fs::write(h.join("php-sessions"), "").unwrap(); // arquivo no lugar da pasta: o php.ini para aqui, sem internet
        let c = Cfg { bin: fwd(&h.join("bin")), ..Cfg::default() };
        fs::create_dir_all(&c.bin).unwrap();
        let p = Pkg { id: "php", label: "PHP".into(), url: format!("file:///{}", fwd(&zip)), sha256: sha256_de(&zip), mb: 0, dir: h.join("bin/php/php-8.4.99"), check: "php-cgi.exe", top: String::new() };
        let r = install_pkg(&App::new(h.clone()), &c, &p);
        let sobrou: Vec<_> = fs::read_dir(&c.bin).unwrap().flatten().map(|e| e.file_name()).collect();
        let _ = fs::remove_dir_all(&h);
        assert!(r.is_err() && sobrou.is_empty(), "{r:?} {sobrou:?}");
    }

    #[test]
    fn php_instalado_antes_do_mailpit_ja_aponta_para_ele() {
        let h = std::env::temp_dir().join(format!("elefante-teste-sendmail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let c = Cfg { bin: fwd(&h), ..Cfg::default() };
        let no_ini = mailpit_do_ini(&c);
        let mailpit = pkgs(&c).into_iter().find(|p| p.id == "mailpit").unwrap();
        fs::create_dir_all(&mailpit.dir).unwrap();
        fs::write(mailpit.dir.join(mailpit.check), "").unwrap();
        assert!(no_ini.is_file(), "{}", no_ini.display());
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn aviso_de_versao_do_app_e_a_mais_nova_da_bin_vale() {
        assert_eq!(versao_da_pasta("redis-x64-5.0.14.1"), [5, 0, 14, 1]);
        assert_eq!(versao_da_pasta("httpd-2.4.65-250724-Win64-VS17"), [2, 4, 65]);
        assert_eq!(versao_da_pasta("Mailpit 1.31.5"), [1, 31, 5]);
        assert!(versao_da_pasta("mailpit").is_empty());

        let h = std::env::temp_dir().join(format!("elefante-teste-do-app-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let poe = |f: &str| {
            fs::create_dir_all(h.join(f).parent().unwrap()).unwrap();
            fs::write(h.join(f), "").unwrap();
        };
        let c = Cfg { bin: fwd(&h), apache: "httpd-2.4.65-x".into(), ..Cfg::default() };
        let avisos = || DO_APP.into_iter().filter_map(|q| atualizacao_do_app(&c, q)).map(|a| format!("{} {} {} {}", a.nome, a.de, a.para, a.instalada)).collect::<Vec<_>>();
        assert!(avisos().is_empty(), "o que não está instalado não tem aviso");
        for f in ["mailpit/1.22.3/mailpit.exe", "redis/redis-x64-5.0.14.1/redis-server.exe", "memcached/memcached-1.4.5/memcached.exe", "memcached/memcached-1.6.8-win64-mingw/memcached.exe", "apache/httpd-2.4.65-x/bin/httpd.exe"] {
            poe(f);
        }
        assert_eq!(avisos(), ["Apache 2.4.65 2.4.66 false", "Redis 5.0.14.1 8.10.3 false", "Mailpit 1.22.3 1.31.5 false"]);
        assert!(memcached_exe(&c).unwrap().to_string_lossy().contains("1.6.8"), "a mais nova, e não a primeira da pasta");
        poe("mailpit/mailpit.exe"); // instalado sem a pasta da versão, por um Elefante anterior
        poe("mailpit/mailpit-1.31.5/mailpit.exe");
        assert!(mailpit_exe(&c).unwrap().to_string_lossy().contains("1.31.5"));
        assert_eq!(avisos().len(), 2, "o Mailpit já está na nova");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn download_diferente_do_publicado_e_recusado() {
        let f = std::env::temp_dir().join(format!("elefante-teste-conferir-{}.txt", std::process::id()));
        fs::write(&f, "abc").unwrap();
        let p = |sha: &str| Pkg { id: "x", label: "X".into(), url: String::new(), sha256: Some(sha.into()), mb: 0, dir: PathBuf::new(), check: "", top: String::new() };
        assert!(conferir(&p("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"), &f).is_ok());
        assert!(conferir(&p(&"0".repeat(64)), &f).unwrap_err().contains("chegou diferente"));
        let h = hash_de(&f, "SHA512").unwrap();
        assert_eq!(firewall::b64(&bytes_do_hex(&h)), "3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==");
        let _ = fs::remove_file(&f);
    }

    // Vai à internet: as fontes que publicam o hash na hora respondem no formato esperado.
    #[test]
    #[ignore = "usa a internet: rode `cargo test fontes_real -- --ignored`"]
    fn fontes_real_publicam_o_hash() {
        for p in pkgs(&Cfg::default()).iter().filter(|p| p.id == "python") {
            assert_eq!(sha512_do_nuget(&p.url).unwrap().len(), 88);
        }
        for u in ["https://getcomposer.org/download/latest-stable/composer.phar.sha256sum", "https://curl.se/ca/cacert.pem.sha256"] {
            assert!(primeira_palavra(&baixar_texto(u, "x").unwrap()).is_some(), "{u}");
        }
    }

    #[test]
    fn memcached_servidor_do_pacote_e_extensao_do_php_ativo() {
        let h = std::env::temp_dir().join(format!("elefante-teste-memcached-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let url = |php: &str| pkgs(&Cfg { bin: fwd(&h), php: php.into(), ..Cfg::default() }).into_iter().find(|p| p.id == "memcached-ext").map(|p| p.url);
        assert!(url("php-8.4.28-nts-Win32-vs17-x64").unwrap().ends_with("/php_memcached-3.4.0-8.4-nts-vs17-x64.zip"));
        assert!(url("php-7.4.33-Win32-vc15-x64").unwrap().ends_with("/php_memcached-3.4.0-7.4-ts-vc15-x64.zip"));
        assert_eq!(url("php-5.6.40-Win32-vc11-x64"), None, "sem build oficial antes do 7.2: o item some");

        let c = Cfg { bin: fwd(&h), ..Cfg::default() };
        let srv = pkgs(&c).into_iter().find(|p| p.id == "memcached").unwrap();
        assert!(!pkg_installed(&c, &srv));
        fs::create_dir_all(h.join("memcached/memcached-1.6.8-win64-mingw")).unwrap();
        fs::write(h.join("memcached/memcached-1.6.8-win64-mingw/memcached.exe"), "").unwrap();
        assert!(pkg_installed(&c, &srv), "a pasta por versão do pacote conta");

        // DLL da extensão em ext\, as bibliotecas dela ao lado do php.exe, .pdb fica de fora, e liga no php.ini
        let (zip, php) = (h.join("zip"), h.join("php"));
        for d in [&zip, &php.join("ext")] {
            fs::create_dir_all(d).unwrap();
        }
        for f in ["php_memcached.dll", "libmemcached.dll", "libhashkit.dll", "libmemcached.pdb", "memcached.ini"] {
            fs::write(zip.join(f), f).unwrap();
        }
        fs::write(php.join("php.ini"), "[PHP]
extension=curl
").unwrap();
        instalar_extensao(&zip, &php, "memcached").unwrap();
        assert!(php.join("ext/php_memcached.dll").is_file() && php.join("libmemcached.dll").is_file() && php.join("libhashkit.dll").is_file());
        assert!(!php.join("php_memcached.dll").exists() && !php.join("libmemcached.pdb").exists());
        assert_eq!(fs::read_to_string(php.join("php.ini")).unwrap(), "[PHP]
extension=curl
extension=memcached
");
        fs::remove_file(zip.join("php_memcached.dll")).unwrap();
        assert!(instalar_extensao(&zip, &php, "memcached").unwrap_err().contains("faltou o php_memcached.dll"));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn opcache_so_carrega_antes_do_85() {
        assert!(opcache_ini("php-8.4.27-Win32-vs17-x64").starts_with("zend_extension=opcache\n"));
        assert!(opcache_ini("php-5.6.40-Win32-vc11-x64").contains("zend_extension=opcache"));
        let v85 = opcache_ini("php-8.5.12-nts-Win32-vs17-x64");
        assert!(!v85.contains("zend_extension") && v85.contains("opcache.enable=1"));
        assert!(!opcache_ini("php-9.0.0-Win32").contains("zend_extension"));
    }

    #[test]
    fn sha256_do_windows_confere_com_o_valor_conhecido() {
        let f = std::env::temp_dir().join(format!("elefante-teste-sha-{}.txt", std::process::id()));
        fs::write(&f, "abc").unwrap();
        assert_eq!(sha256_de(&f).as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        let _ = fs::remove_file(&f);
        assert_eq!(sha256_de(&f), None, "arquivo que sumiu nunca confere");
    }

    #[test]
    fn patch_so_no_mesmo_ramo_e_tipo() {
        let d = |pasta: &str| PhpDisponivel { pasta: pasta.into(), versao: String::new(), ts: true, tamanho: String::new(), instalada: false, url: String::new(), sha256: String::new() };
        let lista = [
            d("php-8.5.1-Win32-vs17-x64"),     // outro ramo: é minor, não patch
            d("php-8.4.28-nts-Win32-vs17-x64"), // NTS: outro tipo
            d("php-8.4.29-Win32-vs17-x64"),
            d("php-8.4.28-Win32-vs17-x64"),
            d("php-8.4.10-Win32-vs17-x64"), // mais velha
        ];
        assert_eq!(patch_novo("php-8.4.27-Win32-vs17-x64", &lista).unwrap().pasta, "php-8.4.29-Win32-vs17-x64", "a mais nova do ramo");
        assert_eq!(patch_novo("php-8.4.28-nts-Win32-vs17-x64", &lista), None, "já está na última");
        assert_eq!(patch_novo("php-8.4.29-Win32-vs17-x64", &lista), None);
        assert_eq!(patch_novo("php-8.3.1-Win32-vs16-x64", &lista), None, "sem a 8.3 na lista");
        assert_eq!(patch_novo("httpd-2.4.62", &lista), None, "nome fora do padrão");
    }

    #[test]
    fn config_vai_junto_com_o_caminho_novo() {
        let b = std::env::temp_dir().join(format!("elefante-teste-patch-{}", std::process::id()));
        let (velha, nova) = (b.join("php-8.4.27-Win32-vs17-x64"), b.join("php-8.4.28-Win32-vs17-x64"));
        for p in [velha.join("ext"), nova.join("ext")] {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(velha.join("php.ini"), format!("extension_dir=\"{}/ext\"\nmemory_limit=1G\nzend_extension=php_xdebug-3.5.3-8.4-ts-vs17-x86_64.dll\n", fwd(&velha))).unwrap();
        fs::write(velha.join("ext/php_xdebug-3.5.3-8.4-ts-vs17-x86_64.dll"), "xdebug").unwrap();
        fs::write(velha.join("ext/php_gd.dll"), "velha").unwrap();
        fs::write(nova.join("ext/php_gd.dll"), "nova").unwrap();
        for (p, f) in [(&velha, "libmemcached.dll"), (&velha, "php8ts.dll"), (&velha, "anotacoes.txt"), (&nova, "php8ts.dll")] {
            fs::write(p.join(f), fwd(p)).unwrap();
        }

        levar_config(&velha, &nova).unwrap();
        let ini = fs::read_to_string(nova.join("php.ini")).unwrap();
        assert!(ini.contains(&format!("extension_dir=\"{}/ext\"", fwd(&nova))) && ini.contains("memory_limit=1G"), "{ini}");
        assert_eq!(fs::read_to_string(nova.join("ext/php_xdebug-3.5.3-8.4-ts-vs17-x86_64.dll")).unwrap(), "xdebug", "DLL que só a velha tinha");
        assert_eq!(fs::read_to_string(nova.join("ext/php_gd.dll")).unwrap(), "nova", "a DLL da versão nova não é sobrescrita");
        assert!(nova.join("libmemcached.dll").is_file(), "a biblioteca da extensão fica ao lado do php.exe");
        assert_eq!(fs::read_to_string(nova.join("php8ts.dll")).unwrap(), fwd(&nova));
        assert!(!nova.join("anotacoes.txt").exists());
        let _ = fs::remove_dir_all(&b);
    }

    // php.ini em ANSI: gravar por cima apagaria tudo o que está nele.
    #[test]
    fn php_ini_que_nao_abre_para_antes_de_mudar_algo() {
        let b = std::env::temp_dir().join(format!("elefante-teste-ini-ansi-{}", std::process::id()));
        let (zip, php, nova) = (b.join("zip"), b.join("php"), b.join("nova"));
        for p in [&zip, &php.join("ext"), &nova.join("ext")] {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(zip.join("php_memcached.dll"), "").unwrap();
        let ansi = b"; configura\xe7\xe3o\r\nmemory_limit=1G\r\n";
        fs::write(php.join("php.ini"), ansi).unwrap();

        assert!(instalar_extensao(&zip, &php, "memcached").unwrap_err().contains("php.ini"));
        assert_eq!(fs::read(php.join("php.ini")).unwrap(), ansi, "o php.ini fica como estava");
        assert!(!php.join("ext/php_memcached.dll").exists(), "com a DLL na ext, Componentes diria instalado");
        assert!(levar_config(&php, &nova).unwrap_err().contains("php.ini"));
        let _ = fs::remove_dir_all(&b);
    }

    #[test]
    fn php_ativo_sem_o_modulo_do_apache_8_conta_como_instalado() {
        let h = std::env::temp_dir().join(format!("elefante-teste-php-nts-{}", std::process::id()));
        for php in ["php-8.4.29-nts-Win32-vs17-x64", "php-5.6.40-Win32-vc11-x64"] {
            let c = Cfg { bin: fwd(&h), php: php.into(), ..Cfg::default() };
            let p = pkgs(&c).into_iter().find(|p| p.id == "php").unwrap();
            assert!(!pkg_installed(&c, &p));
            fs::create_dir_all(&p.dir).unwrap();
            fs::write(p.dir.join("php.exe"), "").unwrap();
            assert!(pkg_installed(&c, &p), "{php}");
        }
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn hash_na_saida_do_certutil() {
        let h = "cdbb85b45f38f282f05764ca08648b5f92db99c75b8c6e6d3b9f8f1f7d6c5b4a";
        assert_eq!(hash_do_certutil(&format!("SHA256 hash of a.zip:\r\n{h}\r\nCertUtil: -hashfile command completed successfully.\r\n")).as_deref(), Some(h));
        assert_eq!(hash_do_certutil(&format!("x\n{}\n", h.as_bytes().chunks(2).map(|c| std::str::from_utf8(c).unwrap().to_uppercase()).collect::<Vec<_>>().join(" "))).as_deref(), Some(h), "Windows antigo");
        assert_eq!(hash_do_certutil("CertUtil: erro\n"), None);
    }

    #[test]
    fn lista_oficial_so_x64_e_nova_primeiro() {
        let z = |p: &str| format!(r#"{{"zip":{{"path":"{p}","size":"32MB","sha256":"abc"}}}}"#);
        let json = format!(
            r#"{{"8.3":{{"version":"8.3.9","ts-vs16-x64":{a},"nts-vs16-x64":{b},"ts-vs16-x86":{c},"source":{{"path":"x"}}}},
                 "8.5":{{"version":"8.5.1-1","nts-vs17-x64":{d},"ts-vs17-x64":{e}}},
                 "8.4":{{"version":"8.4.2-1","ts-vs17-x64":{f}}},"lixo":{{"version":"1.0","ts-vc9-x64":{{"zip":{{"path":"../../fora.zip","sha256":"a"}}}}}},"sem":{{"x":1}}}}"#,
            a = z("php-8.3.9-Win32-vs16-x64.zip"),
            b = z("php-8.3.9-nts-Win32-vs16-x64.zip"),
            c = z("php-8.3.9-Win32-vs16-x86.zip"),
            d = z("php-8.5.1-1-nts-Win32-vs17-x64.zip"),
            e = z("php-8.5.1-1-Win32-vs17-x64.zip"),
            f = z("php-8.4.2-1-Win32-vs17-x64.zip"),
        );
        let l = ler_releases(&json, &["php-8.4.2-Win32-vs17-x64".to_string()]).unwrap();
        assert_eq!(
            l.iter().map(|p| p.pasta.as_str()).collect::<Vec<_>>(),
            ["php-8.5.1-Win32-vs17-x64", "php-8.5.1-nts-Win32-vs17-x64", "php-8.4.2-Win32-vs17-x64", "php-8.3.9-Win32-vs16-x64", "php-8.3.9-nts-Win32-vs16-x64"],
            "sem x86, sem caminho perigoso, TS antes da NTS"
        );
        assert!(l[2].instalada && !l[0].instalada, "a revisão do pacote não atrapalha reconhecer a versão instalada");
        assert_eq!((l[0].versao.as_str(), l[0].url.as_str()), ("8.5.1", "https://downloads.php.net/~windows/releases/php-8.5.1-1-Win32-vs17-x64.zip"), "a pasta perde a revisão, o endereço não");
        assert!(ler_releases("<html>", &[]).is_err());
    }
}

