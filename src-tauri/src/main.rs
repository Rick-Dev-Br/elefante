#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, RunEvent, State, WindowEvent,
};

mod apache;
mod components;
mod dbtools;
mod envpath;
mod extras;
mod firewall;
mod jobs;
mod limpeza;
mod menu;
mod nginx;
mod ngrok;
mod phpini;
mod procs;
mod project;
mod wfp;
mod xdebug;

const NO_WINDOW: u32 = 0x0800_0000;
// Também a ordem do "Iniciar ambiente": o banco e o cache sobem antes de quem usa eles.
const SERVICES: [&str; 7] = ["mysql", "postgres", "redis", "memcached", "apache", "nginx", "mailpit"];
const PHP_CGI: u16 = 9123; // php-cgi do Nginx (FastCGI), sempre só em 127.0.0.1
const PHP_CGI_APACHE: u16 = 9124; // php-cgi do Apache com PHP NTS: o dele, para um servidor nunca parar o PHP do outro
// PHP escolhido por site, um php-cgi por versão: Nginx em 9130, 9131...; Apache em 9160, 9161...
// ponytail: até 30 versões diferentes ao mesmo tempo; passou disso, as portas do Nginx encostam nas do Apache
const PHP_CGI_SITES: u16 = 9130;
const PHP_CGI_SITES_APACHE: u16 = 9160;
const PHP_CGI_FILHOS: &str = "4"; // pedidos que cada php-cgi atende ao mesmo tempo
// Onde um serviço escuta: só esta máquina, ou todas as placas de rede (abre para outros aparelhos da rede).
// IP de uma placa (ex.: 192.168.0.10) fica de fora: o Elefante e os .env dos projetos conectam em 127.0.0.1.
const ENDERECOS: [&str; 2] = ["127.0.0.1", "0.0.0.0"];
// A tela do Mailpit só responde por estes nomes: sem isso, uma página da internet leria os e-mails por DNS rebinding.
// Pela variável, e não por --allowed-hosts: o Mailpit antigo, sem essa opção, deixaria de subir.
const MAILPIT_SO_LOCAL: (&str, &str) = ("MP_ALLOWED_HOSTS", "localhost,127.0.0.1");
// Arquivo do projeto que o Apache e o Nginx não entregam: log, banco SQLite, chave e *.env
const NAO_SERVIR: &str = r"\.(log|sqlite3?(-wal|-shm|-journal)?|key|pem|pfx|p12|ppk|env)$";
const SMTP_DO_SENDMAIL: &str = "MP_SENDMAIL_SMTP_ADDR"; // o `mailpit sendmail` do php.ini lê a porta SMTP daqui
const ESPERA_PORTA: Duration = Duration::from_secs(15); // servidor web, Mailpit e php-cgi abrem bem antes disso
const ESPERA_MARIADB: Duration = Duration::from_secs(60); // MariaDB e PostgreSQL: podem estar recuperando dados depois de uma queda (e o MariaDB, gravando ao parar)

// Editável em <app_data>/config.json (criado na primeira execução).
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Cfg {
    bin: String,
    www: String,
    apache: String,
    php: String,
    mysql: String,
    http_port: u16,  // Apache
    https_port: u16, // Apache
    mysql_port: u16,
    postgres_port: u16,
    nginx_http_port: u16,
    nginx_https_port: u16,
    redis_port: u16,
    memcached_port: u16,
    mailpit_smtp_port: u16,
    mailpit_web_port: u16,
    domain: String,
    ssl: bool,
    auto_start: bool, // iniciar os serviços quando o Elefante abre
    web: String,      // só para config antiga: quando Apache e Nginx eram um ou outro, escolhia qual (ver load_cfg)
    nginx: String,
    env_auto: bool, // trocar a versão também atualiza o PATH do Windows (envpath.rs)
    backups: String,   // pasta dos backups de banco: fora da pasta de dados, que o desinstalador pode apagar
    backup_auto: bool, // um backup a cada 24 h com o MariaDB ligado (dbtools.rs)
    // Quem sobe no "Iniciar ambiente". None = config de antes desta escolha: o load_cfg monta a partir de `web`.
    #[serde(skip_serializing_if = "Option::is_none")]
    iniciar: Option<Vec<String>>,
    escuta: BTreeMap<String, String>, // endereço de cada serviço (um de ENDERECOS); quem falta escuta só em 127.0.0.1
    terminal: String, // id de terminais_instalados(); o que não está instalado abre o cmd
    proxies: BTreeMap<String, u16>, // site que repassa para um servidor de desenvolvimento: nome → porta em 127.0.0.1
    node: String,   // pasta do Node ativo em <bin>/nodejs; vazio (ou pasta apagada) = a 1ª com o node.exe
    python: String, // pasta do Python ativo em <bin>/python; vazio (ou pasta apagada) = a 1ª com o python.exe
    php_sites: BTreeMap<String, String>, // site → pasta do PHP dele em <bin>/php; sem entrada (ou pasta apagada) = o PHP ativo
}

impl Cfg {
    // Endereço em que o serviço escuta. Sem escolha salva, o seguro: só esta máquina.
    fn ip(&self, svc: &str) -> &str {
        self.escuta.get(svc).map_or("127.0.0.1", String::as_str)
    }

    // Endereço de cada porta. A tela do Mailpit fica sempre só nesta máquina: ela não tem senha e mostra todos os
    // e-mails; para a rede vai só o SMTP, que é o que outro aparelho precisa para enviar.
    fn ip_porta(&self, svc: &str, porta: u16) -> &str {
        if svc == "mailpit" && porta == self.mailpit_web_port { "127.0.0.1" } else { self.ip(svc) }
    }

    // Marcado para subir no "Iniciar ambiente".
    fn sobe(&self, svc: &str) -> bool {
        self.iniciar.iter().flatten().any(|s| s == svc)
    }

    // Todas as portas configuradas: nenhuma pode repetir, porque dois serviços não escutam na mesma.
    fn portas_todas(&self) -> [u16; 10] {
        [self.http_port, self.https_port, self.nginx_http_port, self.nginx_https_port, self.mysql_port, self.postgres_port, self.redis_port, self.memcached_port, self.mailpit_smtp_port, self.mailpit_web_port]
    }
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            // instalação nova: pastas próprias do Elefante (quem já tem config.json mantém as dele)
            bin: "C:/elefante/bin".into(),
            www: "C:/elefante/www".into(),
            apache: "httpd-2.4.66-VS17".into(),
            php: "php-8.4.29-Win32-vs17-x64".into(), // TS: precisa do php8apache2_4.dll
            mysql: "mariadb-10.6.28-winx64".into(),
            http_port: 80,
            https_port: 443,
            mysql_port: 3306,
            postgres_port: 5432,
            nginx_http_port: 8080, // fora da 80/443: o Apache e o Nginx podem rodar juntos
            nginx_https_port: 8443,
            redis_port: 6379,
            memcached_port: 11211,
            mailpit_smtp_port: 1025,
            mailpit_web_port: 8025,
            domain: "lvh.me".into(), // *.lvh.me já resolve p/ 127.0.0.1, sem mexer no hosts
            ssl: true,
            auto_start: false,
            web: "apache".into(),
            nginx: "nginx-1.28.0".into(),
            env_auto: false,
            backups: "C:/elefante/backups".into(),
            backup_auto: true,
            iniciar: None,
            escuta: BTreeMap::new(),
            terminal: "wt".into(), // Windows Terminal: abas e cmd, PowerShell e Git Bash no mesmo lugar
            proxies: BTreeMap::new(),
            node: String::new(),
            python: String::new(),
            php_sites: BTreeMap::new(),
        }
    }
}

struct App {
    home: PathBuf,
    procs: Mutex<HashMap<String, Child>>, // serviços ("apache"...) e processos do painel ("proc:<id>")
    caidos: Mutex<Vec<String>>,           // quem parou sem ninguém pedir; o menu::watch avisa
    iniciando: Mutex<HashSet<String>>,    // serviços subindo agora (a bandeja e a janela podem pedir juntas)
    subiu_com: Mutex<HashMap<String, (Cfg, String)>>, // config e sites com que cada serviço subiu: os dois podem mudar com ele no ar
}

impl App {
    fn new(home: PathBuf) -> Self {
        App { home, procs: Mutex::default(), caidos: Mutex::default(), iniciando: Mutex::default(), subiu_com: Mutex::default() }
    }
}

// Assinatura da lista de sites: muda quando uma pasta aparece, some ou muda de raiz.
fn sites_signature(c: &Cfg) -> String {
    let pastas = list_sites(c).iter().map(|s| format!("{}={}", s.name, s.root)).collect::<Vec<_>>().join(";");
    let proxies = list_proxies(c).iter().map(|p| format!("{}>{}", p.name, p.porta)).collect::<Vec<_>>().join(";");
    // o PHP de cada site entra pela versão própria (php_cgis): editar o config.json à mão também recarrega
    format!("{pastas}|{proxies}|{:?}", php_extras(c))
}

#[derive(Serialize)]
struct Site {
    name: String,
    url: String,
    url_ssl: String,
    dir: String,  // pasta do projeto: Terminal, VS Code, Pasta e sugestão de Processos
    root: String, // o que o servidor web entrega: a pasta do projeto, public/ ou dist/
    php: String,  // PHP escolhido para o site ("" = o ativo)
}

// Site sem pasta: nome.lvh.me repassa para 127.0.0.1:<porta> (Vite, Next, Node).
#[derive(Serialize)]
struct Proxy {
    name: String,
    url: String,
    url_ssl: String,
    porta: u16,
}

#[derive(Serialize)]
struct Status {
    apache: bool,
    nginx: bool,
    mysql: bool,
    postgres: bool,
    redis: bool,
    memcached: bool,
    mailpit: bool,
    mailpit_ok: bool,
    postgres_ok: bool,
    redis_ok: bool,
    memcached_ok: bool,
    iniciar: Vec<&'static str>,                     // o que o "Iniciar ambiente" sobe (marcados e instalados)
    enderecos: BTreeMap<&'static str, Vec<String>>, // "ip:porta" de cada serviço
    ip_rede: Option<String>,                        // IP deste PC na rede local: o endereço para abrir de outro aparelho
    http_port: u16,                                 // porta dos links dos sites (botão Web)
    mailpit_web_port: u16,
    ssl_ready: bool,
    php: String,
    node: String,   // pasta do Node ativo ("" sem nenhum)
    python: String, // pasta do Python ativo ("" sem nenhum)
    apache_ver: String, // Apache ativo: a tela confere o VC++ 2012 de novo quando ele ou o PHP mudam
    xdebug: bool,
    www: String,
    sites: Vec<Site>,
    proxies: Vec<Proxy>,
    ngrok_ok: bool,                         // ngrok na bin: a tela mostra o botão de compartilhar
    compartilhado: Option<(String, String)>, // (site, link público) enquanto o ngrok estiver no ar
    bloqueio: Option<firewall::Bloqueio>,   // bloqueio de rede ligado: aviso no topo de todas as telas
    config_ilegivel: bool, // config.json sem leitura: a tela avisa que valem os valores padrão até salvar os Ajustes
}

// true enquanto o config.json estiver ilegível (o load_cfg roda a cada 2 s pelo status).
static CONFIG_ILEGIVEL: AtomicBool = AtomicBool::new(false);

fn load_cfg(home: &Path) -> Cfg {
    let f = home.join("config.json");
    // BOM (Notepad/PowerShell) quebraria o parse
    let mut c: Cfg = match fs::read_to_string(&f).map(|s| serde_json::from_str(s.trim_start_matches('\u{feff}'))) {
        Ok(Ok(c)) => {
            CONFIG_ILEGIVEL.store(false, Ordering::Relaxed);
            c
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // 1ª execução: pastas do Elefante. Para usar as de outra instalação, troque a bin e a pasta dos sites em Ajustes.
            let c = Cfg::default();
            let _ = gravar_atomico(&f, &serde_json::to_string_pretty(&c).unwrap());
            c
        }
        // Ilegível (JSON quebrado, salvo em ANSI, preso por outro programa): segue com o padrão, que o próximo Salvar
        // grava por cima. Antes, uma cópia do arquivo (uma vez cada vez que ele fica ilegível, não a cada leitura).
        _ => {
            if !CONFIG_ILEGIVEL.swap(true, Ordering::Relaxed) {
                let _ = fs::copy(&f, home.join("config.json.bak"));
            }
            Cfg::default()
        }
    };
    // Config de antes da escolha por serviço: o "Iniciar" subia o servidor de `web`, o MariaDB e o Mailpit.
    if c.iniciar.is_none() {
        c.iniciar = Some(vec![c.web.clone(), "mysql".into(), "mailpit".into()]);
    }
    c
}

// Portas dos links dos sites e do APP_URL: as do Apache, a não ser que só o Nginx esteja marcado para subir.
fn portas_dos_links(c: &Cfg) -> (u16, u16) {
    if !c.sobe("apache") && c.sobe("nginx") { (c.nginx_http_port, c.nginx_https_port) } else { (c.http_port, c.https_port) }
}

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

// Caminho do jeito do Windows (barra invertida), como vai pro PATH e pro Firewall.
fn win_path(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\")
}

// Para comparar caminhos: o Windows não diferencia maiúsculas, "/" de "\" nem a barra do fim.
fn path_key(p: &str) -> String {
    p.trim().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

// Pasta que o servidor web entrega. Laravel e parecidos: public/. Astro e Vite guardam só arquivos soltos em
// public/ e geram o site em dist/: se public/ não tem página de entrada e dist/ tem, vale dist/.
fn raiz_do_site(dir: &Path) -> PathBuf {
    let public = dir.join("public");
    if !public.is_dir() {
        return dir.to_path_buf();
    }
    let dist = dir.join("dist");
    let sem_entrada = !public.join("index.php").exists() && !public.join("index.html").exists();
    if sem_entrada && dist.join("index.html").exists() { dist } else { public }
}

fn urls_do_site(c: &Cfg, name: &str) -> (String, String) {
    let (http, https) = portas_dos_links(c);
    let port = if http == 80 { String::new() } else { format!(":{http}") };
    let sport = if https == 443 { String::new() } else { format!(":{https}") };
    (format!("http://{name}.{}{port}", c.domain), format!("https://{name}.{}{sport}", c.domain))
}

// Nomes que abrem o site padrão (a pasta de todos os sites), em expressão regular: localhost ou o nome do PC (sem
// ponto), um IP e o próprio domínio. Uma página da internet que aponta o nome dela para 127.0.0.1 (DNS rebinding) chega
// com um nome com ponto, e leria a lista e os arquivos dos projetos.
fn nomes_do_padrao(c: &Cfg) -> String {
    format!(r"[a-z0-9_-]+|[0-9.]+|\[[0-9a-f:]+\]|{}", c.domain.replace('.', r"\."))
}

// O nome do proxy vira endereço (nome.lvh.me) e linha de config: minúsculas, números e hífen, sem hífen nas pontas.
fn nome_de_proxy_ok(n: &str) -> bool {
    (1..=63).contains(&n.len())
        && n.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        && !n.starts_with('-')
        && !n.ends_with('-')
}

// Proxies valendo. Nome igual ao de uma pasta dos sites fica de fora (a pasta ganha); nome inválido (config.json
// editado à mão) também, porque vira linha de config.
fn list_proxies(c: &Cfg) -> Vec<Proxy> {
    c.proxies
        .iter()
        .filter(|(n, &p)| nome_de_proxy_ok(n) && p != 0 && !Path::new(&c.www).join(n).is_dir())
        .map(|(n, &porta)| {
            let (url, url_ssl) = urls_do_site(c, n);
            Proxy { name: n.clone(), url, url_ssl, porta }
        })
        .collect()
}

// Todos os nomes de site (pastas e proxies): certificado e hosts.
fn nomes_dos_sites(c: &Cfg) -> Vec<String> {
    list_sites(c).into_iter().map(|s| s.name).chain(list_proxies(c).into_iter().map(|p| p.name)).collect()
}

fn list_sites(c: &Cfg) -> Vec<Site> {
    let mut v: Vec<Site> = fs::read_dir(&c.www)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            // nome vira hostname: só caracteres seguros
            if !name.chars().all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch)) {
                return None;
            }
            let dir = e.path();
            let root = raiz_do_site(&dir);
            let (url, url_ssl) = urls_do_site(c, &name);
            Some(Site {
                url,
                url_ssl,
                php: php_escolhido(c, &name).unwrap_or_default(),
                name,
                dir: fwd(&dir),
                root: fwd(&root),
            })
        })
        .collect();
    v.sort_by_key(|s| s.name.to_lowercase());
    v
}

// PHP escolhido para um site, se ainda estiver na bin com o php-cgi.exe (é por ele que o servidor web roda o site).
fn php_escolhido(c: &Cfg, site: &str) -> Option<String> {
    c.php_sites.get(site).filter(|v| Path::new(&c.bin).join("php").join(v).join("php-cgi.exe").is_file()).cloned()
}

// Versões escolhidas em algum site, fora a ativa: cada uma ganha um php-cgi (os sites da mesma versão dividem).
// Em ordem: a posição dá a porta.
fn php_extras(c: &Cfg) -> Vec<String> {
    let mut v: Vec<String> = list_sites(c).into_iter().map(|s| s.php).filter(|p| !p.is_empty() && *p != c.php).collect();
    v.sort();
    v.dedup();
    v
}

// Porta do php-cgi do site no servidor (base: PHP_CGI_SITES ou PHP_CGI_SITES_APACHE). None: o site usa o PHP ativo.
fn porta_php_do_site(c: &Cfg, extras: &[String], base: u16, site: &Site) -> Option<u16> {
    (site.php != c.php).then(|| extras.iter().position(|v| *v == site.php)).flatten().map(|i| base + i as u16)
}

// A config com o PHP do site em que `dir` fica (a pasta do projeto ou uma de dentro): o terminal, os processos e o
// Preparar do site usam o php e o composer da versão dele.
fn cfg_da_pasta(c: &Cfg, dir: &str) -> Cfg {
    let k = path_key(dir);
    let mut novo = c.clone();
    if let Some(s) = list_sites(c).into_iter().find(|s| !s.php.is_empty() && (k == path_key(&s.dir) || k.starts_with(&format!("{}\\", path_key(&s.dir))))) {
        novo.php = s.php;
    }
    novo
}

// Lê só o fim do arquivo: um laravel.log de 84 MB custa o mesmo que um de 84 KB. O tamanho vem do arquivo aberto;
// o da listagem do Windows fica defasado enquanto outro processo escreve.
fn tail_n(f: &Path, bytes: usize) -> String {
    let Ok(mut a) = fs::File::open(f) else { return String::new() };
    let tam = a.seek(SeekFrom::End(0)).unwrap_or(0);
    let ini = tam.saturating_sub(bytes as u64);
    let mut buf = Vec::new();
    if a.seek(SeekFrom::Start(ini)).is_err() || a.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    if ini == 0 {
        return String::from_utf8_lossy(&buf).trim().to_string();
    }
    // Cortou no meio: pula o resto do caractere e, se a primeira quebra estiver perto, o resto da linha.
    let corte = buf.iter().position(|b| b & 0xC0 != 0x80).unwrap_or(0);
    let s = String::from_utf8_lossy(&buf[corte..]);
    let linha = s.find('\n').filter(|&i| i < s.len() / 2).map_or(0, |i| i + 1);
    s[linha..].trim().to_string()
}

fn tail(f: &Path) -> String {
    tail_n(f, 700)
}

// Onde fica a saída da execução anterior de um serviço ou processo (mysql.out -> mysql.anterior).
fn log_anterior(log: &Path) -> PathBuf {
    log.with_extension("anterior")
}

// Cria o processo com a saída no log, dentro de um job próprio (jobs.rs).
fn lancar(mut cmd: Command, log: &Path) -> Result<Child, String> {
    // Sem isso, religar depois de uma queda apagava o motivo dela.
    // ponytail: guarda 1 execução; duas falhas seguidas ao religar já substituem a da queda
    let _ = fs::rename(log, log_anterior(log));
    // append: o botão Limpar zera o arquivo com o processo rodando, e ele segue escrevendo do começo, sem buraco de zeros
    let f = fs::OpenOptions::new().create(true).append(true).open(log).map_err(|e| e.to_string())?;
    cmd.creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(f.try_clone().map_err(|e| e.to_string())?)
        .stderr(f);
    let ch = cmd.spawn().map_err(|e| e.to_string())?;
    jobs::adotar(&ch);
    Ok(ch)
}

// Espera as portas abrirem; sem porta, só confere se o processo segue vivo até o limite.
// Ok(true) = pronto. Ok(false) = passou do limite com o processo vivo. Err = ele morreu (e o job já foi fechado).
fn esperar(ch: &mut Child, log: &Path, portas: &[u16], limite: Duration) -> Result<bool, String> {
    let inicio = Instant::now();
    loop {
        if let Ok(Some(st)) = ch.try_wait() {
            let t = tail(log);
            let dica = if t.contains("must be writable") || t.contains("already in use") {
                "\n\nDica: outro MariaDB está usando esta pasta de dados (talvez outro Elefante aberto na bandeja)."
            } else {
                ""
            };
            jobs::encerrar(ch); // fecha o job (e algum filho que tenha sobrado)
            return Err(format!("Encerrou logo ao iniciar ({st}):\n{t}{dica}"));
        }
        if !portas.is_empty() && portas.iter().all(|&p| porta_aberta(p)) {
            return Ok(true);
        }
        if inicio.elapsed() >= limite {
            return Ok(portas.is_empty());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

// Sobe o serviço e volta quando as portas abrirem. Passou do limite: encerra e devolve o motivo.
fn spawn(cmd: Command, log: &Path, portas: &[u16]) -> Result<Child, String> {
    let mut ch = lancar(cmd, log)?;
    if esperar(&mut ch, log, portas, ESPERA_PORTA)? {
        return Ok(ch);
    }
    jobs::encerrar(&mut ch);
    let lista = portas.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
    Err(format!("O serviço ligou, mas a porta {lista} seguiu fechada por {} s. Confira o fim do log abaixo e inicie de novo.\n{}", ESPERA_PORTA.as_secs(), tail(log)))
}

fn porta_aberta(p: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], p)), Duration::from_millis(300)).is_ok()
}

// bind(0.0.0.0) não enxerga quem escuta só em 127.0.0.1 (ex.: MariaDB): testa os dois. Sem conectar, porque numa porta
// livre o Windows segura a conexão até o limite.
fn in_use(p: u16) -> bool {
    ["0.0.0.0", "127.0.0.1"].iter().any(|ip| TcpListener::bind((*ip, p)).is_err())
}

// Portas em que o serviço escuta: o que o iniciar espera abrir e o que o Painel mostra.
fn portas(c: &Cfg, svc: &str) -> Vec<u16> {
    let web = |http, https| if c.ssl { vec![http, https] } else { vec![http] };
    match svc {
        "apache" => web(c.http_port, c.https_port),
        "nginx" => web(c.nginx_http_port, c.nginx_https_port),
        "postgres" => vec![c.postgres_port],
        "redis" => vec![c.redis_port],
        "memcached" => vec![c.memcached_port],
        "mailpit" => vec![c.mailpit_smtp_port, c.mailpit_web_port],
        _ => vec![c.mysql_port],
    }
}

// O que o "Iniciar ambiente" sobe: os marcados, na ordem de SERVICES. PostgreSQL, Mailpit, Redis e Memcached são opcionais: marcados sem
// estar instalados ficam de fora em silêncio (a config antiga marca o Mailpit mesmo para quem não tem).
fn marcados(c: &Cfg) -> Vec<&'static str> {
    SERVICES
        .into_iter()
        .filter(|s| c.sobe(s) && match *s { "postgres" => postgres_exe(c).is_some(), "mailpit" => mailpit_exe(c).is_some(), "redis" => redis_exe(c).is_some(), "memcached" => memcached_exe(c).is_some(), _ => true })
        .collect()
}

// Sobe os marcados e depois os processos marcados: o que falhar vira um aviso na janela e não impede os outros.
fn iniciar_marcados(app: &AppHandle) {
    let st = app.state::<App>();
    for s in marcados(&load_cfg(&st.home)) {
        if let Err(e) = do_start(&st, s) {
            menu::erro(app, &e);
        }
    }
    if let Err(e) = procs::start_autorun(&st) {
        menu::erro(app, &e);
    }
}

// php-cgi (FastCGI) de cada servidor web: (nome no mapa de processos, porta do PHP ativo, base dos PHP por site).
// Cada servidor tem os seus: parar um nunca derruba o PHP do outro.
fn php_cgi(svc: &str) -> Option<(&'static str, u16, u16)> {
    match svc {
        "nginx" => Some(("php-cgi", PHP_CGI, PHP_CGI_SITES)),
        "apache" => Some(("php-cgi-apache", PHP_CGI_APACHE, PHP_CGI_SITES_APACHE)),
        _ => None,
    }
}

// Os php-cgi que o servidor precisa: (nome, pasta do PHP, porta). O do PHP ativo (o Apache só com PHP sem módulo) e um
// por versão escolhida em algum site ("php-cgi:<pasta>"). Sobem e param junto com o servidor.
fn php_cgis(c: &Cfg, svc: &str) -> Vec<(String, String, u16)> {
    let Some((id, porta, base)) = php_cgi(svc) else { return Vec::new() };
    let ativo = (svc == "nginx" || apache::usa_fastcgi(c)).then(|| (id.to_string(), c.php.clone(), porta));
    ativo.into_iter().chain(php_extras(c).into_iter().zip(base..).map(|(v, p)| (format!("{id}:{v}"), v, p))).collect()
}

// Log de um php-cgi: o ":" do nome não vale em nome de arquivo.
fn log_php_cgi(logs: &Path, id: &str) -> PathBuf {
    logs.join(format!("{}.out", id.replace(':', "-")))
}

// ponytail: PHP_CGI_FILHOS pedidos por vez em cada versão; aumente lá se um projeto precisar de mais
fn subir_php_cgi(st: &App, c: &Cfg, logs: &Path, id: &str, pasta: &str, porta: u16) -> Result<(), String> {
    let php = Path::new(&c.bin).join("php").join(pasta);
    if !php.join("php-cgi.exe").exists() {
        return Err(format!("php-cgi.exe não encontrado em {}", fwd(&php)));
    }
    let mut cgi = Command::new(php.join("php-cgi.exe"));
    cgi.arg("-b").arg(format!("127.0.0.1:{porta}")).arg("-c").arg(php.join("php.ini"));
    cgi.env("PHP_FCGI_MAX_REQUESTS", "0"); // sem isso ele encerra sozinho a cada 500 requisições
    cgi.env("PHP_FCGI_CHILDREN", PHP_CGI_FILHOS); // com um só, um site que chama outro esperaria por ele mesmo
    cgi.env(SMTP_DO_SENDMAIL, smtp_mailpit(c));
    let ch = spawn(cgi, &log_php_cgi(logs, id), &[porta])?;
    st.procs.lock().unwrap().insert(id.to_string(), ch);
    Ok(())
}

// Sobe os php-cgi do servidor; se um falhar, para os que já subiram.
fn subir_php_cgis(st: &App, c: &Cfg, logs: &Path, svc: &str) -> Result<(), String> {
    for (id, pasta, porta) in php_cgis(c, svc) {
        subir_php_cgi(st, c, logs, &id, &pasta, porta).inspect_err(|_| parar_php_cgis(st, svc))?;
    }
    Ok(())
}

// Para os php-cgi do servidor pelo nome, inclusive os de uma versão que nenhum site usa mais.
fn parar_php_cgis(st: &App, svc: &str) {
    let Some((id, _, _)) = php_cgi(svc) else { return };
    let dele = |k: &str| k == id || k.strip_prefix(id).is_some_and(|r| r.starts_with(':'));
    let ids: Vec<String> = st.procs.lock().unwrap().keys().filter(|k| dele(k)).cloned().collect();
    for k in ids {
        do_stop(st, &k);
    }
}

// IP deste PC na rede local. O connect do UDP não manda nada: só faz o Windows escolher a placa que sai para a rede.
fn ip_rede() -> Option<String> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

// Endereço SMTP do Mailpit para o `mailpit sendmail` (o mail() do PHP), que sem isso usaria sempre a 1025.
fn smtp_mailpit(c: &Cfg) -> String {
    format!("127.0.0.1:{}", c.mailpit_smtp_port)
}

// Trava de instância única: o 2º Elefante só pede ao 1º que mostre a janela e sai.
// Sem isso, fechar a janela (que só esconde) e abrir de novo criava um 2º app brigando pelos mesmos serviços.
fn single_instance(app: &AppHandle) -> bool {
    match TcpListener::bind(("127.0.0.1", 47831)) {
        Ok(l) => {
            let app = app.clone();
            thread::spawn(move || {
                for _ in l.incoming() {
                    show(&app);
                }
            });
            true
        }
        Err(_) => {
            let _ = TcpStream::connect(("127.0.0.1", 47831));
            false
        }
    }
}

fn do_start(st: &App, svc: &str) -> Result<(), String> {
    if st.procs.lock().unwrap().contains_key(svc) {
        return Ok(());
    }
    // Já tem um pedido subindo este serviço: sem isso, o 2º veria a porta ocupada pelo 1º e daria "Porta em uso".
    if !st.iniciando.lock().unwrap().insert(svc.to_string()) {
        return Ok(());
    }
    let r = iniciar(st, svc);
    st.iniciando.lock().unwrap().remove(svc);
    match &r {
        Ok(()) => extras::registrar(&st.home, &format!("{svc} iniciado")),
        Err(e) => extras::registrar(&st.home, &format!("{svc} não iniciou: {e}")),
    }
    r
}

fn iniciar(st: &App, svc: &str) -> Result<(), String> {
    let c = load_cfg(&st.home);
    let mut ports = portas(&c, svc);
    parar_php_cgis(st, svc); // sobrou de um servidor que caiu: seguraria a porta
    ports.extend(php_cgis(&c, svc).into_iter().map(|(_, _, p)| p));
    if let Some(port) = ports.iter().copied().find(|&p| in_use(p)) {
        let quem = extras::port_owner(port).map(|o| format!(" por {} (PID {})", o.name, o.pid)).unwrap_or_default();
        return Err(format!("Porta {port} já está em uso{quem}. Feche esse programa (ou mude a porta nas Preferências)."));
    }
    let logs = st.home.join("logs");
    fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    let sites = sites_signature(&c); // antes de gerar os arquivos: pasta criada durante a subida recarrega
    let child = match svc {
        "nginx" => nginx::start(st, &c, &logs)?,
        "apache" => {
            let conf = apache::write_apache(&st.home, &c)?;
            subir_php_cgis(st, &c, &logs, "apache")?;
            spawn(apache::comando(&c, &conf), &logs.join("apache.out"), &portas(&c, "apache")).inspect_err(|_| parar_php_cgis(st, "apache"))?
        }
        "redis" => {
            let exe = redis_exe(&c).ok_or_else(|| format!("O Redis ainda não está em {}/redis. Instale em Ajustes → Componentes.", c.bin))?;
            let data = st.home.join("redis-data"); // onde ele grava o dump.rdb: na pasta de dados do app, não na bin
            fs::create_dir_all(&data).map_err(|e| e.to_string())?;
            let mut cmd = Command::new(exe);
            cmd.args(["--port".into(), c.redis_port.to_string(), "--bind".into(), c.ip("redis").to_string(), "--dir".into(), fwd(&data)]);
            spawn(cmd, &logs.join("redis.out"), &ports)?
        }
        "memcached" => {
            let exe = memcached_exe(&c).ok_or_else(|| format!("O Memcached ainda não está em {}/memcached. Instale em Ajustes → Componentes.", c.bin))?;
            let mut cmd = Command::new(exe);
            // -U 0: sem UDP (o 1.4 abria a UDP 11211 sozinho, fora do que o Painel mostra)
            cmd.args(["-l", c.ip("memcached"), "-p", &c.memcached_port.to_string(), "-U", "0"]);
            spawn(cmd, &logs.join("memcached.out"), &ports)?
        }
        "mysql" => {
            let _ = fs::remove_file(logs.join(dbtools::RAIO_X)); // o MariaDB caiu com o raio-X gravando: o arquivo tem os valores das consultas
            let base = Path::new(&c.bin).join("mysql").join(&c.mysql);
            let data = st.home.join("mysql-data");
            if !data.join("mysql").exists() {
                let out = Command::new(base.join("bin/mysql_install_db.exe"))
                    .arg(format!("--datadir={}", fwd(&data)))
                    .creation_flags(NO_WINDOW)
                    .output()
                    .map_err(|e| format!("mysql_install_db: {e}"))?;
                if !out.status.success() {
                    return Err(format!("Falha ao criar o banco:\n{}", String::from_utf8_lossy(&out.stderr)));
                }
            }
            let mut cmd = Command::new(base.join("bin/mysqld.exe"));
            cmd.args([
                opcoes_do_mysql(&st.home), // o MariaDB só aceita esta como a primeira
                format!("--basedir={}", fwd(&base)),
                format!("--datadir={}", fwd(&data)),
                format!("--port={}", c.mysql_port),
                format!("--bind-address={}", c.ip("mysql")),
                "--skip-name-resolve".into(),
                "--character-set-server=utf8mb4".into(),
                "--max-allowed-packet=1G".into(), // o padrão de 16 MB barra dump com linha grande
                "--console".into(),
            ]);
            let log = logs.join("mysql.out");
            let mut ch = lancar(cmd, &log)?;
            // Passou do limite vivo: segue ligado. Pode estar recuperando dados e não deve ser encerrado no meio.
            esperar(&mut ch, &log, &ports, ESPERA_MARIADB)?;
            ch
        }
        "postgres" => {
            let exe = postgres_dos_dados(&c, &st.home).ok_or_else(|| format!("O PostgreSQL ainda não está em {}/postgresql. Instale em Ajustes → Componentes.", c.bin))?;
            let data = st.home.join("postgres-data");
            if !data.join("PG_VERSION").exists() {
                // 1ª vez: o usuário postgres sem senha (trust), que o pg_hba.conf aceita só desta máquina, como o root do MariaDB
                let out = Command::new(exe.with_file_name("initdb.exe"))
                    .args(["-D", &fwd(&data), "-U", "postgres", "-A", "trust", "-E", "UTF8", "--locale=C"])
                    .creation_flags(NO_WINDOW)
                    .output()
                    .map_err(|e| format!("initdb: {e}"))?;
                if !out.status.success() {
                    return Err(format!("O PostgreSQL ficou sem a pasta de dados. O motivo costuma estar no fim da saída:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
                }
            }
            let mut cmd = Command::new(&exe);
            cmd.args(["-D".into(), fwd(&data), "-p".into(), c.postgres_port.to_string(), "-h".into(), c.ip("postgres").to_string()]);
            let log = logs.join("postgres.out");
            let mut ch = lancar(cmd, &log)?;
            // passou do limite vivo: segue ligado, como o MariaDB
            if esperar(&mut ch, &log, &ports, ESPERA_MARIADB)? {
                // a porta abre antes de aceitar conexão ("the database system is starting up"): o pg_isready sai com 1
                // enquanto recusa, com 0 quando aceita e com 2 se ninguém responde
                let inicio = Instant::now();
                let porta = c.postgres_port.to_string();
                let recusando = || {
                    let r = Command::new(exe.with_file_name("pg_isready.exe")).args(["-q", "-h", "127.0.0.1", "-p", &porta]).creation_flags(NO_WINDOW).status();
                    r.is_ok_and(|s| s.code() == Some(1))
                };
                while inicio.elapsed() < ESPERA_MARIADB && recusando() {
                    thread::sleep(Duration::from_millis(200));
                }
            }
            ch
        }
        "mailpit" => {
            let exe = mailpit_exe(&c).ok_or_else(|| format!("Mailpit não encontrado em {}/mailpit", c.bin))?;
            let mut cmd = Command::new(exe);
            cmd.env(MAILPIT_SO_LOCAL.0, MAILPIT_SO_LOCAL.1).args([
                "--listen".into(),
                format!("{}:{}", c.ip_porta("mailpit", c.mailpit_web_port), c.mailpit_web_port),
                "--smtp".into(),
                format!("{}:{}", c.ip("mailpit"), c.mailpit_smtp_port),
                "--database".into(),
                fwd(&st.home.join("mailpit.db")),
            ]);
            spawn(cmd, &logs.join("mailpit.out"), &ports)?
        }
        _ => return Err("serviço desconhecido".into()),
    };
    st.subiu_com.lock().unwrap().insert(svc.to_string(), (c, sites)); // antes do processo: quem o acha no ar já acha a config dele
    st.procs.lock().unwrap().insert(svc.to_string(), child);
    Ok(())
}

fn do_stop(st: &App, svc: &str) {
    parar(st, svc);
    if matches!(svc, "apache" | "nginx") {
        ngrok::conferir(st);
    }
}

fn parar(st: &App, svc: &str) {
    // o PHP do servidor web (pelo nome, sem olhar o PHP ativo: ele pode ter trocado com o php-cgi ligado)
    parar_php_cgis(st, svc);
    let child = st.procs.lock().unwrap().remove(svc);
    let Some(mut ch) = child else { return };
    extras::registrar(&st.home, &format!("{svc} parado"));
    // MariaDB, PostgreSQL e Redis: pede pra desligar direito (o Redis só grava as últimas chaves assim). Com o Windows
    // desligando, processo novo (mysqladmin, pg_ctl) falha com 0xc0000142 e mostra erro, então aí encerra direto.
    if matches!(svc, "mysql" | "postgres" | "redis") && !shutting_down() {
        // a porta e a pasta de quando ele subiu: pelas dos Ajustes, o pedido não chegaria nele (ou chegaria em outro)
        let c = st.subiu_com.lock().unwrap().remove(svc).map_or_else(|| load_cfg(&st.home), |(c, _)| c);
        let desligar = if svc == "mysql" {
            let admin = Path::new(&c.bin).join("mysql").join(&c.mysql).join("bin/mysqladmin.exe");
            Some((admin, vec!["-uroot".to_string(), "-h127.0.0.1".into(), format!("-P{}", c.mysql_port), "shutdown".into()]))
        } else if svc == "redis" {
            redis_exe(&c).map(|e| (e.with_file_name("redis-cli.exe"), ["-h", "127.0.0.1", "-p", &c.redis_port.to_string(), "shutdown", "save"].map(String::from).to_vec()))
        } else {
            let data = fwd(&st.home.join("postgres-data"));
            postgres_dos_dados(&c, &st.home).map(|e| (e.with_file_name("pg_ctl.exe"), ["stop", "-D", data.as_str(), "-m", "fast", "-w", "-t", "10"].map(String::from).to_vec()))
        };
        let aceito = desligar.is_some_and(|(exe, args)| Command::new(exe).args(args).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success()));
        // o mysqladmin volta antes de o MariaDB gravar tudo; os outros dois só voltam com o serviço parado
        let limite = if svc == "mysql" && aceito { ESPERA_MARIADB } else { Duration::from_secs(5) };
        let inicio = Instant::now();
        while ch.try_wait().ok().flatten().is_none() && inicio.elapsed() < limite {
            thread::sleep(Duration::from_millis(100));
        }
    }
    // Apache/Nginx têm pai + filhos: o job encerra a árvore toda (sem abrir taskkill.exe)
    jobs::encerrar(&mut ch);
    if svc == "mysql" {
        let _ = fs::remove_file(st.home.join("logs").join(dbtools::RAIO_X)); // parado no meio de uma gravação do raio-X
    }
}

#[link(name = "user32")]
extern "system" {
    fn GetSystemMetrics(index: i32) -> i32;
}

fn shutting_down() -> bool {
    const SM_SHUTTINGDOWN: i32 = 0x2000;
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

#[allow(clippy::zombie_processes)] // quem sai do mapa já terminou: o try_wait o recolheu
fn running(st: &App, svc: &str) -> bool {
    let mut p = st.procs.lock().unwrap();
    let saiu = match p.get_mut(svc) {
        None => return false,
        Some(ch) => ch.try_wait(),
    };
    if matches!(saiu, Ok(None)) {
        return true;
    }
    let mut ch = p.remove(svc).unwrap(); // acabou de ser achado acima
    drop(p);
    // Processo do painel que terminou com sucesso (ex.: npm run build) não caiu: só acabou.
    if svc.starts_with("proc:") && matches!(saiu, Ok(Some(s)) if s.success()) {
        return false;
    }
    jobs::encerrar(&mut ch); // filho que sobrou (o Apache tem pai + filhos) seguraria a porta
    if !shutting_down() {
        st.caidos.lock().unwrap().push(svc.to_string()); // do_stop tira do mapa antes: parar de propósito nunca chega aqui
    }
    false
}

// A config com que o serviço subiu, enquanto ele estiver no ar. As portas salvas nos Ajustes só valem na próxima subida:
// até lá, nelas pode estar outro programa.
fn no_ar(st: &App, svc: &str) -> Option<Cfg> {
    if running(st, svc) { st.subiu_com.lock().unwrap().get(svc).map(|(c, _)| c.clone()) } else { None }
}

// O Apache ou o Nginx no ar ainda está com os sites de antes? `agora` é a assinatura dos sites salvos.
fn sites_mudaram(st: &App, agora: &str) -> bool {
    ["apache", "nginx"].iter().any(|w| running(st, w) && st.subiu_com.lock().unwrap().get(*w).is_some_and(|(_, sites)| sites != agora))
}

// Texto do aviso quando algo para sozinho, com o fim do log de quem parou.
fn aviso_de_queda(st: &App, svc: &str) -> String {
    let logs = st.home.join("logs");
    let (texto, log) = match svc {
        "apache" => ("O Apache parou sozinho. Ligue de novo no Painel.".to_string(), logs.join("apache-error.log")),
        "nginx" => ("O Nginx parou sozinho. Ligue de novo no Painel.".to_string(), logs.join("nginx-error.log")),
        "mysql" => ("O MariaDB parou sozinho. Ligue de novo no Painel.".to_string(), logs.join("mysql.out")),
        "postgres" => ("O PostgreSQL parou sozinho. Ligue de novo no Painel.".to_string(), logs.join("postgres.out")),
        "redis" => ("O Redis parou sozinho. Ligue de novo no Painel.".to_string(), logs.join("redis.out")),
        "memcached" => ("O Memcached parou sozinho. Ligue de novo no Painel.".to_string(), logs.join("memcached.out")),
        "mailpit" => ("O Mailpit parou sozinho. Ligue de novo no Painel.".to_string(), logs.join("mailpit.out")),
        x if x.starts_with("php-cgi") => {
            let (id, pasta) = x.split_once(':').unwrap_or((x, ""));
            let web = if id == "php-cgi" { "Nginx" } else { "Apache" };
            let qual = if pasta.is_empty() { String::new() } else { format!(" {pasta}") };
            (format!("O PHP{qual} do {web} parou sozinho. Reinicie o {web} no Painel."), log_php_cgi(&logs, x))
        }
        "ngrok" => ("O link público do ngrok caiu. Compartilhe o site de novo na tela Sites.".to_string(), logs.join("ngrok.log")),
        x => {
            let id = x.trim_start_matches("proc:");
            let nome = procs::load(&st.home).into_iter().find(|p| p.id == id).map_or_else(|| id.to_string(), |p| p.name);
            (format!("O processo \"{nome}\" parou com erro. Ligue de novo em Processos."), logs.join(format!("proc-{id}.log")))
        }
    };
    let fim = tail(&log);
    if fim.is_empty() { texto } else { format!("{texto} Se parar outra vez, o motivo costuma estar nestas últimas linhas:\n\n{fim}") }
}

#[tauri::command(async)]
fn status(st: State<App>) -> Status {
    let c = load_cfg(&st.home);
    Status {
        apache: running(&st, "apache"),
        nginx: running(&st, "nginx"),
        mysql: running(&st, "mysql"),
        postgres: running(&st, "postgres"),
        redis: running(&st, "redis"),
        memcached: running(&st, "memcached"),
        mailpit: running(&st, "mailpit"),
        mailpit_ok: mailpit_exe(&c).is_some(),
        postgres_ok: postgres_exe(&c).is_some(),
        redis_ok: redis_exe(&c).is_some(),
        memcached_ok: memcached_exe(&c).is_some(),
        iniciar: marcados(&c),
        enderecos: SERVICES.iter().map(|&s| (s, portas(&c, s).iter().map(|&p| format!("{}:{p}", c.ip_porta(s, p))).collect())).collect(),
        ip_rede: ip_rede(),
        http_port: portas_dos_links(&c).0,
        mailpit_web_port: c.mailpit_web_port,
        ssl_ready: c.ssl && st.home.join("ssl/site.crt").exists(),
        sites: list_sites(&c),
        proxies: list_proxies(&c),
        ngrok_ok: Path::new(&c.bin).join("ngrok/ngrok.exe").is_file(),
        compartilhado: ngrok::link(&st),
        php: c.php.clone(),
        node: nome_da_pasta(node_dir(&c)),
        python: nome_da_pasta(components::python_dir(&c)),
        apache_ver: c.apache.clone(),
        xdebug: xdebug::ligado(&c),
        www: c.www,
        bloqueio: firewall::bloqueio(&st.home),
        config_ilegivel: CONFIG_ILEGIVEL.load(Ordering::Relaxed),
    }
}

#[tauri::command(async)]
fn start(st: State<App>, svc: String) -> Result<(), String> {
    do_start(&st, &svc)
}

#[tauri::command(async)]
fn stop(st: State<App>, svc: String) {
    do_stop(&st, &svc)
}

// O my.ini do usuário, se existir. As opções da linha de comando (porta, pasta de dados...) valem por cima dele.
fn opcoes_do_mysql(home: &Path) -> String {
    let ini = home.join("mysql/my.ini");
    if ini.is_file() { format!("--defaults-file={}", fwd(&ini)) } else { "--no-defaults".into() }
}

// Configuração do usuário para o Apache e o Nginx: <web>/extra/*.conf (geral) e <web>/extra/sites/<site>.conf.
// O app inclui e nunca apaga. Devolve a linha do include geral, ou vazio sem nenhum arquivo.
fn include_geral(dir: &Path, linha: &str) -> String {
    let extra = dir.join("extra");
    if tem_conf(&extra) { linha.replace("{}", &fwd(&extra)) } else { String::new() }
}

fn include_do_site(dir: &Path, site: &str, linha: &str) -> String {
    let f = dir.join("extra/sites").join(format!("{site}.conf"));
    if f.is_file() { linha.replace("{}", &fwd(&f)) } else { String::new() }
}

fn tem_conf(dir: &Path) -> bool {
    fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("conf")))
}

// Confere a configuração antes de parar o servidor no ar: um erro num arquivo do usuário o deixaria fora.
// Sem arquivo do usuário não confere: o -t do Apache leva cerca de 1 s.
fn conferir_conf(home: &Path, c: &Cfg, web: &str) -> Result<(), String> {
    let extra = home.join(web).join("extra");
    if !tem_conf(&extra) && !tem_conf(&extra.join("sites")) {
        return Ok(());
    }
    let mut cmd = if web == "apache" {
        apache::comando(c, &apache::write_apache(home, c)?)
    } else {
        nginx::write_nginx(home, c)?;
        nginx::comando(home, c)
    };
    let out = cmd.arg("-t").creation_flags(NO_WINDOW).output().map_err(|e| format!("{web}: {e}"))?;
    let msg = String::from_utf8_lossy(&out.stderr);
    // o Nginx também tenta abrir as portas no -t: "syntax is ok" já diz que os arquivos estão certos
    if out.status.success() || msg.contains("syntax is ok") {
        return Ok(());
    }
    Err(format!("O servidor segue no ar como estava. Corrija a sua configuração em {} e recarregue:\n{}", fwd(&extra), msg.trim()))
}

// Reescreve os sites a partir de www\ e reinicia o Apache e o Nginx que estiverem rodando.
fn do_reload(st: &App) -> Result<(), String> {
    let mut r = Ok(());
    for web in ["apache", "nginx"] {
        if running(st, web) && r.is_ok() {
            r = conferir_conf(&st.home, &load_cfg(&st.home), web);
            if r.is_ok() {
                parar(st, web); // sem o do_stop: o link público segue se o servidor voltar na mesma porta
                r = do_start(st, web);
            }
        }
    }
    ngrok::conferir(st);
    r
}

#[tauri::command(async)]
fn reload_sites(st: State<App>) -> Result<(), String> {
    do_reload(&st)
}

const CA_NAME: &str = "Elefante Local CA";

#[tauri::command(async)]
fn ssl_trusted() -> bool {
    Command::new("certutil")
        .args(["-user", "-store", "Root", CA_NAME])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// Instala a CA no repositório do USUÁRIO (sem admin). O Windows mostra um diálogo de confirmação.
// Chrome/Edge usam esse repositório; Firefox tem o próprio e não é coberto.
#[tauri::command(async)]
fn trust_ca(st: State<App>) -> Result<(), String> {
    trust(&st.home)
}

fn trust(home: &Path) -> Result<(), String> {
    let ca = home.join("ssl/ca.crt");
    if !ca.exists() {
        return Err("Inicie o Apache uma vez para gerar o certificado.".into());
    }
    let out = Command::new("certutil")
        .args(["-user", "-addstore", "Root"])
        .arg(ca)
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err("Instalação cancelada ou negada.".into()) }
}

// Cada <bin>/<pasta>/<versão>/<exe>: (versão, caminho)
fn exes_por_versao(c: &Cfg, pasta: &str, exe: &str) -> Vec<(Vec<u32>, PathBuf)> {
    fs::read_dir(Path::new(&c.bin).join(pasta))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (components::versao_da_pasta(&e.file_name().to_string_lossy()), e.path().join(exe)))
        .filter(|(_, p)| p.exists())
        .collect()
}

// <bin>/<pasta>/<versão>/<exe> (a versão mais nova que estiver lá) ou <bin>/<pasta>/<exe>
fn exe_opcional(c: &Cfg, pasta: &str, exe: &str) -> Option<PathBuf> {
    let direto = || Some(Path::new(&c.bin).join(pasta).join(exe)).filter(|p| p.exists());
    exes_por_versao(c, pasta, exe).into_iter().max().map(|(_, p)| p).or_else(direto)
}

fn mailpit_exe(c: &Cfg) -> Option<PathBuf> {
    exe_opcional(c, "mailpit", "mailpit.exe")
}

// bin\postgresql\bin ou bin\postgresql\<versão>\bin (o zip oficial traz a pasta pgsql, que vira a da versão)
fn postgres_exe(c: &Cfg) -> Option<PathBuf> {
    exe_opcional(c, "postgresql", "bin/postgres.exe")
}

// O que abre a pasta de dados: ela só serve na versão principal que a criou (o PG_VERSION dela: "18", ou "9.6" nos
// antigos). Sem dados ainda, ou sem essa versão na bin, o mais novo.
fn postgres_dos_dados(c: &Cfg, home: &Path) -> Option<PathBuf> {
    let dos_dados: Vec<u32> = fs::read_to_string(home.join("postgres-data/PG_VERSION")).unwrap_or_default().trim().split('.').filter_map(|n| n.parse().ok()).collect();
    let da_versao = exes_por_versao(c, "postgresql", "bin/postgres.exe").into_iter().filter(|(v, _)| !dos_dados.is_empty() && v.starts_with(&dos_dados)).max();
    da_versao.map(|(_, p)| p).or_else(|| postgres_exe(c))
}

fn redis_exe(c: &Cfg) -> Option<PathBuf> {
    exe_opcional(c, "redis", "redis-server.exe")
}

fn memcached_exe(c: &Cfg) -> Option<PathBuf> {
    exe_opcional(c, "memcached", "memcached.exe")
}

// PATH do httpd.exe com a pasta do PHP ativo na frente: o mod_php carrega a extensão, mas o Windows só acha as DLLs
// que ela usa (libmemcached.dll, as do intl...) na pasta do exe ou no PATH, e o exe aqui é o do Apache.
fn path_do_apache(c: &Cfg) -> String {
    let php = win_path(&Path::new(&c.bin).join("php").join(&c.php));
    std::env::var("PATH").map_or(php.clone(), |p| format!("{php};{p}"))
}

fn explorer(p: &str) -> Result<(), String> {
    Command::new("explorer.exe").arg(p.replace('/', "\\")).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn notepad(p: &Path) -> Result<(), String> {
    if !p.exists() {
        return Err(format!("O arquivo ainda não existe: {}", fwd(p)));
    }
    Command::new("notepad.exe").arg(p).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// Só http(s)://host[:porta]/caminho?a=b com caracteres simples: vai para o `cmd start`, então &, %, aspas e espaço ficam fora.
fn url_simples(url: &str) -> bool {
    (url.starts_with("http://") || url.starts_with("https://")) && url.chars().all(|ch| ch.is_ascii_alphanumeric() || ":/.-_?=".contains(ch))
}

fn browse(url: &str) -> Result<(), String> {
    if !url_simples(url) {
        return Err("URL inválida".into());
    }
    Command::new("cmd").args(["/c", "start", "", url]).creation_flags(NO_WINDOW).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn save_cfg(home: &Path, c: &Cfg) -> Result<(), String> {
    gravar_atomico(&home.join("config.json"), &serde_json::to_string_pretty(c).unwrap()).map_err(|e| e.to_string())
}

// Grava inteiro ou nada: escreve em <arquivo>.tmp e troca pelo nome (o rename substitui o arquivo existente).
// Uma queda no meio deixa o arquivo anterior intacto.
fn gravar_atomico(arquivo: &Path, texto: &str) -> std::io::Result<()> {
    let mut tmp = arquivo.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, texto)?;
    fs::rename(&tmp, arquivo)
}

#[tauri::command(async)]
fn terminal(st: State<App>) -> Result<(), String> {
    let c = load_cfg(&st.home);
    open_terminal(&c, &c.www)
}

// Pasta ativa do Node ou do Python: a escolhida (Painel ou bandeja); sem escolha, ou se ela sumiu, a 1ª com o exe.
fn ferramenta_dir(c: &Cfg, pasta: &str, escolhida: &str, exe: &str) -> Option<PathBuf> {
    let base = Path::new(&c.bin).join(pasta);
    Some(base.join(escolhida))
        .filter(|d| !escolhida.is_empty() && d.join(exe).is_file())
        .or_else(|| fs::read_dir(&base).ok()?.flatten().map(|e| e.path()).find(|p| p.join(exe).is_file()))
}

fn node_dir(c: &Cfg) -> Option<PathBuf> {
    ferramenta_dir(c, "nodejs", &c.node, "node.exe")
}

fn nome_da_pasta(p: Option<PathBuf>) -> String {
    p.and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default()
}

// Versões instaladas do Node ("node") ou do Python ("python"): as pastas com o exe.
fn versoes_de(c: &Cfg, qual: &str) -> Vec<String> {
    let (pasta, exe) = if qual == "node" { ("nodejs", "node.exe") } else { ("python", "python.exe") };
    let base = Path::new(&c.bin).join(pasta);
    menu::versions(&base).into_iter().filter(|v| base.join(v).join(exe).is_file()).collect()
}

// Vale nos terminais e processos abertos daqui em diante, e no PATH do Windows com a opção ligada (o menu::watch
// percebe a troca).
fn trocar_ferramenta(st: &App, qual: &str, versao: &str) -> Result<String, String> {
    let nome = match qual {
        "node" => "Node.js",
        "python" => "Python",
        _ => return Err("Ferramenta desconhecida.".into()),
    };
    let mut c = load_cfg(&st.home);
    if !versoes_de(&c, qual).iter().any(|v| v == versao) {
        return Err(format!("O {nome} {versao} saiu da pasta bin. Atualize a tela e escolha outro."));
    }
    if qual == "node" { c.node = versao.into() } else { c.python = versao.into() }
    save_cfg(&st.home, &c)?;
    Ok(format!("Agora o {nome} ativo é {versao}. Vale nos terminais e processos abertos daqui em diante."))
}

// PHP de um site: a pasta de uma versão da bin, ou "" para voltar ao PHP ativo. O servidor web ligado reinicia já
// com ele.
#[tauri::command(async)]
fn site_php(st: State<App>, nome: String, versao: String) -> Result<String, String> {
    let mut c = load_cfg(&st.home);
    if !list_sites(&c).iter().any(|s| s.name == nome) {
        return Err("Esse site saiu da lista. Atualize a tela e tente de novo.".into());
    }
    if versao.is_empty() {
        c.php_sites.remove(&nome);
    } else {
        let php = Path::new(&c.bin).join("php");
        if !menu::versions(&php).contains(&versao) || !php.join(&versao).join("php-cgi.exe").is_file() {
            return Err(format!("O PHP {versao} saiu da pasta bin (ou veio sem o php-cgi.exe). Atualize a tela e escolha outro."));
        }
        c.php_sites.insert(nome.clone(), versao.clone());
    }
    save_cfg(&st.home, &c)?;
    do_reload(&st)?;
    Ok(if versao.is_empty() {
        format!("{nome} volta a usar o PHP ativo ({}).", c.php)
    } else {
        format!("{nome} agora roda no {versao}. O terminal, os processos e o Preparar desse site também usam ele.")
    })
}

#[tauri::command(async)]
fn ferramenta_trocar(st: State<App>, qual: String, versao: String) -> Result<String, String> {
    trocar_ferramenta(&st, &qual, &versao)
}

// php, composer, mariadb, node, Git, Python, PIE, ngrok e PostgreSQL da bin (o PATH do terminal e o do Windows partem daqui).
fn tool_dirs(c: &Cfg) -> Vec<PathBuf> {
    let b = Path::new(&c.bin);
    let mut dirs = vec![
        b.join("php").join(&c.php),
        b.join("composer"),
        b.join("mysql").join(&c.mysql).join("bin"),
    ];
    dirs.extend(node_dir(c));
    // Git portátil: cmd tem o git.exe (o caminho que o Git garante estável); ucrt64\bin (2.56+) ou mingw64\bin
    // (até 2.55) tem openssl, curl e companhia. O usr\bin fica de fora: o find e o sort dele trocariam os do Windows.
    let g = b.join("git");
    dirs.extend(Some(g.join("cmd")).filter(|d| d.is_dir()));
    dirs.extend([g.join("ucrt64").join("bin"), g.join("mingw64").join("bin")].into_iter().find(|d| d.is_dir()));
    // Python e o Scripts dele (pip e o que o pip instala); PIE e ngrok, só se estiverem na bin
    if let Some(py) = components::python_dir(c) {
        dirs.extend([py.clone(), py.join("Scripts")].into_iter().filter(|d| d.is_dir()));
    }
    dirs.extend([b.join("pie"), b.join("ngrok")].into_iter().filter(|d| d.is_dir()));
    // psql e pg_dump; no fim, porque a pasta traz DLLs (libpq, OpenSSL) que o PHP também tem, e as dele vêm antes
    dirs.extend(postgres_exe(c).and_then(|e| e.parent().map(Path::to_path_buf)));
    dirs
}

// openssl.cnf do terminal, dos processos e do Novo projeto: o do Apache ativo, senão o do Git da bin
// (ucrt64\etc\ssl no 2.56+, mingw64\ssl antes). Quem já tem um OPENSSL_CONF no Windows fica com o seu.
fn openssl_env(c: &Cfg) -> Option<(&'static str, PathBuf)> {
    if std::env::var_os("OPENSSL_CONF").is_some() {
        return None;
    }
    openssl_conf(c).map(|f| ("OPENSSL_CONF", f))
}

fn openssl_conf(c: &Cfg) -> Option<PathBuf> {
    let (b, g) = (Path::new(&c.bin), Path::new(&c.bin).join("git"));
    [
        b.join("apache").join(&c.apache).join("conf").join("openssl.cnf"),
        g.join("ucrt64").join("etc").join("ssl").join("openssl.cnf"),
        g.join("mingw64").join("ssl").join("openssl.cnf"),
    ]
    .into_iter()
    .find(|f| f.is_file())
}

// PATH com as pastas do tool_dirs na frente (terminal e processos usam o mesmo).
fn tool_path(c: &Cfg) -> String {
    tool_dirs(c)
        .iter()
        .map(|d| d.to_string_lossy().to_string())
        .chain(std::env::var("PATH"))
        .collect::<Vec<_>>()
        .join(";")
}

// Terminais que o Elefante sabe abrir, só os instalados: (id, nome na tela, executável).
fn terminais_instalados(c: &Cfg) -> Vec<(&'static str, &'static str, PathBuf)> {
    let mut v = Vec::new();
    // O wt.exe é um atalho de execução do Windows (um link): confere o link, sem tentar abrir o destino.
    let wt = Path::new(&std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Microsoft\\WindowsApps\\wt.exe");
    if fs::symlink_metadata(&wt).is_ok() {
        v.push(("wt", "Windows Terminal", wt));
    }
    v.push(("powershell", "PowerShell", PathBuf::from("powershell.exe")));
    v.push(("cmd", "Prompt de Comando (cmd)", PathBuf::from("cmd.exe")));
    let git_instalado = Path::new(&std::env::var("ProgramFiles").unwrap_or_default()).join("Git\\git-bash.exe");
    if let Some(g) = exe_opcional(c, "git", "git-bash.exe").or_else(|| git_instalado.exists().then_some(git_instalado)) {
        v.push(("gitbash", "Git Bash", g));
    }
    if let Some(x) = exe_opcional(c, "cmder", "Cmder.exe") {
        v.push(("cmder", "Cmder", x)); // copiado para bin\cmder
    }
    v
}

// O escolhido em Ajustes; se ele saiu do PC, o cmd, que todo Windows tem.
fn terminal_escolhido(c: &Cfg) -> (&'static str, PathBuf) {
    let mut v = terminais_instalados(c);
    let i = v.iter().position(|t| t.0 == c.terminal).or_else(|| v.iter().position(|t| t.0 == "cmd")).unwrap_or(0);
    let (id, _, exe) = v.swap_remove(i);
    (id, exe)
}

#[tauri::command(async)]
fn terminais(st: State<App>) -> Vec<(&'static str, &'static str)> {
    terminais_instalados(&load_cfg(&st.home)).into_iter().map(|(id, nome, _)| (id, nome)).collect()
}

// Terminal com as ferramentas no PATH, começando em `cwd`. O PATH vai pelo ambiente: todos herdam, inclusive a aba
// que o Windows Terminal abre (as abas novas abertas depois pelo "+" dele usam o PATH do Windows).
fn open_terminal(c: &Cfg, cwd: &str) -> Result<(), String> {
    let (id, exe) = terminal_escolhido(c);
    let mut cmd = Command::new(if matches!(id, "cmd" | "powershell") { PathBuf::from("cmd") } else { exe.clone() });
    match id {
        "wt" => cmd.arg("-d").arg(cwd),
        "gitbash" => cmd.arg(format!("--cd={cwd}")),
        "cmder" => cmd.arg("/START").arg(cwd),
        "powershell" => cmd.args(["/c", "start", "", "powershell", "-NoExit"]), // 1º arg do start = título: vazio
        _ => cmd.args(["/c", "start", "", "cmd", "/k"]),
    };
    cmd.env("PATH", tool_path(c))
        .envs(openssl_env(c))
        .env(SMTP_DO_SENDMAIL, smtp_mailpit(c))
        .current_dir(cwd)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("O terminal {} ficou sem abrir ({e}). Escolha outro em Ajustes → Comportamento.", fwd(&exe)))
}

#[tauri::command(async)]
fn open_url(url: String) -> Result<(), String> {
    browse(&url)
}

fn heidi_exe(c: &Cfg) -> Result<PathBuf, String> {
    let exe = Path::new(&c.bin).join("heidisql/heidisql.exe");
    if exe.exists() { Ok(exe) } else { Err(format!("O HeidiSQL ainda não está em {}. Instale em Ajustes → Componentes.", fwd(&exe))) }
}

// Abre o HeidiSQL na tela de sessões, pra você escolher o banco.
fn open_heidi(c: &Cfg) -> Result<(), String> {
    Command::new(heidi_exe(c)?).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn open_db(st: State<App>) -> Result<(), String> {
    open_heidi(&load_cfg(&st.home))
}

#[tauri::command(async)]
fn open_www(st: State<App>) -> Result<(), String> {
    explorer(&load_cfg(&st.home).www)
}

// Ações de um site da lista: folder | terminal | code
#[tauri::command(async)]
fn site_open(st: State<App>, name: String, what: String) -> Result<(), String> {
    let c = load_cfg(&st.home);
    let s = list_sites(&c).into_iter().find(|s| s.name == name).ok_or("Site não encontrado.")?;
    match what.as_str() {
        "folder" => explorer(&s.dir),
        "terminal" => open_terminal(&cfg_da_pasta(&c, &s.dir), &s.dir),
        "code" => {
            let ok = Command::new("cmd").args(["/c", "code", &s.dir]).creation_flags(NO_WINDOW).status().map(|x| x.success()).unwrap_or(false);
            if ok { Ok(()) } else { Err("Não consegui abrir o VS Code (o comando 'code' não está no PATH).".into()) }
        }
        _ => Err("Ação desconhecida.".into()),
    }
}

// Site como proxy: cria ou troca a porta e recarrega o Apache e o Nginx que estiverem no ar.
#[tauri::command(async)]
fn proxy_salvar(st: State<App>, nome: String, porta: u16) -> Result<String, String> {
    let mut c = load_cfg(&st.home);
    let nome = nome.trim().to_ascii_lowercase();
    if !nome_de_proxy_ok(&nome) {
        return Err("Use no nome só letras, números e hífen (ex.: app ou meu-front).".into());
    }
    if Path::new(&c.www).join(&nome).is_dir() {
        return Err(format!("Já existe a pasta {nome} nos sites. Escolha outro nome para o proxy."));
    }
    if porta == 0 {
        return Err("Use uma porta de 1 a 65535.".into());
    }
    if c.portas_todas().contains(&porta) {
        return Err(format!("A porta {porta} é de um serviço do Elefante. Use a do servidor de desenvolvimento (ex.: 5173 do Vite, 3000 do Next)."));
    }
    c.proxies.insert(nome.clone(), porta);
    save_cfg(&st.home, &c)?;
    do_reload(&st)?;
    Ok(format!("Pronto: {nome}.{} abre o que roda em localhost:{porta}.", c.domain))
}

#[tauri::command(async)]
fn proxy_remover(st: State<App>, nome: String) -> Result<String, String> {
    let mut c = load_cfg(&st.home);
    if c.proxies.remove(&nome).is_some() {
        save_cfg(&st.home, &c)?;
        do_reload(&st)?;
    }
    Ok(format!("Proxy {nome} removido."))
}

#[tauri::command(async)]
fn get_config(st: State<App>) -> Cfg {
    load_cfg(&st.home)
}

// Preferências: só valida o básico; as mudanças valem na próxima vez que o serviço iniciar.
#[tauri::command(async)]
fn save_config(st: State<App>, mut cfg: Cfg) -> Result<(), String> {
    // os Ajustes não mostram os proxies, o Node e o Python ativos nem o PHP de cada site: ficam os salvos
    let atual = load_cfg(&st.home);
    (cfg.proxies, cfg.node, cfg.python, cfg.php_sites) = (atual.proxies, atual.node, atual.python, atual.php_sites);
    validar(&cfg)?;
    save_cfg(&st.home, &cfg)
}

fn validar(cfg: &Cfg) -> Result<(), String> {
    let ports = cfg.portas_todas();
    if ports.contains(&0) || (1..ports.len()).any(|i| ports[..i].contains(&ports[i])) {
        return Err("Cada serviço precisa de portas só dele, de 1 a 65535. Troque as repetidas em Serviços e portas.".into());
    }
    // Endereço vira argumento e linha de config (Listen, --bind): só os da lista, nunca texto livre.
    if cfg.escuta.iter().any(|(s, ip)| !SERVICES.contains(&s.as_str()) || !ENDERECOS.contains(&ip.as_str())) {
        return Err("Escolha 127.0.0.1 ou 0.0.0.0 no endereço de cada serviço.".into());
    }
    if cfg.iniciar.iter().flatten().any(|s| !SERVICES.contains(&s.as_str())) {
        return Err("A lista do Iniciar veio com um serviço que o Elefante não tem. Atualize a tela e salve de novo.".into());
    }
    if cfg.web != "apache" && cfg.web != "nginx" {
        return Err("Servidor web inválido.".into());
    }
    if cfg.bin.trim().is_empty() || cfg.www.trim().is_empty() || cfg.backups.trim().is_empty() {
        return Err("Preencha a pasta dos sites, a bin e a de backups.".into());
    }
    if cfg.domain.is_empty() || !cfg.domain.chars().all(|ch| ch.is_ascii_alphanumeric() || ".-".contains(ch)) {
        return Err("Domínio inválido (use letras, números, ponto e hífen).".into());
    }
    Ok(())
}

// A página só sabe que está escondida (document.hidden) quando a webview também se esconde: a janela sozinha não avisa.
fn esconder(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let pagina: &tauri::Webview = w.as_ref();
        let _ = pagina.hide();
        let _ = w.hide();
    }
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let pagina: &tauri::Webview = w.as_ref();
        let _ = pagina.show();
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    // aberto como administrador só para segurar o bloqueio de rede: sem janela, sem bandeja e sem serviços
    let mut args = std::env::args().skip_while(|a| a != firewall::SEGURAR).skip(1);
    if let Some(pedido) = args.next() {
        return firewall::segurar(&pedido);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // ELEFANTE_HOME: pasta de dados alternativa para testes (sem trava de instância única)
            let test_home = std::env::var_os("ELEFANTE_HOME").map(PathBuf::from);
            if test_home.is_none() && !single_instance(app.handle()) {
                std::process::exit(0);
            }
            let home = match test_home {
                Some(h) => h,
                None => app.path().app_data_dir()?,
            };
            fs::create_dir_all(&home)?;
            extras::registrar(&home, &format!("Elefante {} aberto", app.package_info().version));
            app.manage(App::new(home));

            // aberto pelo Windows na inicialização: fica só na bandeja
            if std::env::args().any(|a| a == "--minimizado") {
                esconder(app.handle());
            }
            // Preferência "iniciar serviços ao abrir"
            if load_cfg(&app.state::<App>().home).auto_start {
                let a = app.handle().clone();
                thread::spawn(move || iniciar_marcados(&a));
            }

            // menu da bandeja completo; é refeito sozinho quando o estado muda
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Elefante")
                .menu(&menu::build(app.handle())?)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| menu::handle(app, e.id.as_ref()))
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show(tray.app_handle());
                    }
                })
                .build(app)?;
            menu::watch(app.handle().clone());
            dbtools::vigiar_backup(app.handle().clone());
            Ok(())
        })
        .on_window_event(|w, e| {
            // fechar a janela só esconde; "Sair" fica no menu da bandeja
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                esconder(w.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![status, start, stop, reload_sites, terminal, terminais, open_url, open_www, open_db, ssl_trusted, trust_ca, project::create_project, project::project_preparar, project::sites_info, components::components, components::install_component, components::php_disponiveis, components::php_instalar, components::php_patch, components::php_atualizar_patch, phpini::php_trocar, phpini::versoes, phpini::php_config, phpini::php_aplicar, site_open, proxy_salvar, proxy_remover, ferramenta_trocar, site_php, components::versoes_disponiveis, components::versao_instalar, components::atualizacoes, components::atualizar, ngrok::compartilhar, ngrok::compartilhar_parar, get_config, save_config,
            procs::procs_list, procs::proc_save, procs::proc_delete, procs::proc_autorun, procs::procs_iniciar_marcados, procs::procs_parar_todos, procs::proc_start, procs::proc_stop, procs::proc_log,
            dbtools::db_list, dbtools::db_backup, dbtools::db_backup_um, dbtools::db_backups, dbtools::db_abrir_backups, dbtools::db_criar, dbtools::db_copiar, dbtools::db_apagar, dbtools::db_consultas, dbtools::db_consultas_estado, dbtools::db_heidi, dbtools::db_voltar, dbtools::db_comparar, dbtools::db_raiox_estado, dbtools::db_raiox_ligar, dbtools::db_raiox_parar, dbtools::db_import_sql, dbtools::db_import_legacy,
            extras::porta_dono, extras::encerrar_dono_porta, extras::vcredist_ok, extras::vc2012_falta, extras::adminer_abrir, extras::get_autostart, extras::set_autostart, extras::log_tail, extras::log_lista, extras::log_limpar, extras::registrar_erro, extras::atualizacao_ver, extras::atualizacao_instalar, extras::hosts_faltando, extras::hosts_completar, extras::diagnostico, xdebug::xdebug_toggle, envpath::path_recarregar, limpeza::limpeza_previa, limpeza::limpeza_executar,
            firewall::fw_alvos, firewall::fw_simular, firewall::fw_liberar, firewall::fw_exes, firewall::fw_listar, firewall::fw_outro, firewall::fw_criar, firewall::fw_ligar, firewall::fw_editar, firewall::fw_remover])
        .build(tauri::generate_context!())
        .expect("erro ao iniciar o Elefante")
        .run(|app, ev| {
            if let RunEvent::Exit = ev {
                let st = app.state::<App>();
                procs::stop_all(&st);
                do_stop(&st, "ngrok");
                for s in SERVICES {
                    do_stop(&st, s);
                }
                extras::registrar(&st.home, "Elefante fechado");
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(nome: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("elefante-teste-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn config_com_bom_e_campos_faltando() {
        let h = tmp("cfg");
        let json = "\u{feff}{\"www\":\"D:/meus-sites\",\"http_port\":8081}";
        fs::write(h.join("config.json"), json).unwrap();
        let c = load_cfg(&h);
        assert_eq!(c.www, "D:/meus-sites");
        assert_eq!(c.http_port, 8081);
        assert_eq!(c.https_port, 443, "o que faltou no arquivo usa o padrão");
        assert_eq!(fs::read_to_string(h.join("config.json")).unwrap(), json, "arquivo existente nunca é sobrescrito");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn python_pie_e_ngrok_entram_no_path_so_se_existirem() {
        let h = tmp("path-extras");
        let b = h.join("bin");
        let c = Cfg { bin: fwd(&b), ..Cfg::default() };
        let antes = tool_dirs(&c).len();
        fs::create_dir_all(b.join("python/vazia")).unwrap(); // pasta sem python.exe não conta
        fs::create_dir_all(b.join("python/python-3.14.10/Scripts")).unwrap();
        fs::write(b.join("python/python-3.14.10/python.exe"), "").unwrap();
        fs::create_dir_all(b.join("pie")).unwrap();
        let py = b.join("python").join("python-3.14.10");
        assert_eq!(tool_dirs(&c)[antes..], [py.clone(), py.join("Scripts"), b.join("pie")]);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn node_e_python_ativos_sao_os_escolhidos_ou_o_primeiro_que_existe() {
        let h = tmp("ferramentas");
        let b = h.join("bin");
        for f in ["nodejs/node-v24.10.0-win-x64/node.exe", "nodejs/node-v26.13.1-win-x64/node.exe", "python/python-3.13.11/python.exe", "python/python-3.14.2/python.exe"] {
            fs::create_dir_all(b.join(f).parent().unwrap()).unwrap();
            fs::write(b.join(f), "").unwrap();
        }
        fs::create_dir_all(b.join("nodejs/node-v99-sem-exe")).unwrap();
        let mut c = Cfg { bin: fwd(&b), ..Cfg::default() };
        assert_eq!(versoes_de(&c, "node"), ["node-v24.10.0-win-x64", "node-v26.13.1-win-x64"], "pasta sem node.exe fica de fora");
        assert_eq!(nome_da_pasta(node_dir(&c)), "node-v24.10.0-win-x64", "sem escolha, a 1ª (como antes)");
        c.node = "node-v26.13.1-win-x64".into();
        c.python = "python-3.14.2".into();
        assert_eq!(nome_da_pasta(node_dir(&c)), "node-v26.13.1-win-x64");
        assert_eq!(tool_dirs(&c).iter().filter(|d| d.starts_with(b.join("python"))).count(), 1, "só o Python escolhido vai pro PATH");
        assert_eq!(nome_da_pasta(components::python_dir(&c)), "python-3.14.2");
        c.node = "node-v99-sem-exe".into(); // apagada ou quebrada: volta para a 1ª que funciona
        assert_eq!(nome_da_pasta(node_dir(&c)), "node-v24.10.0-win-x64");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn git_da_bin_no_path_e_openssl_conf_por_ordem() {
        let h = tmp("git-terminal");
        let b = h.join("bin");
        let c = Cfg { bin: fwd(&b), apache: "httpd-2.4".into(), ..Cfg::default() };
        let novo = |p: PathBuf| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "").unwrap();
        };
        let git = |c: &Cfg| tool_dirs(c).into_iter().filter(|d| d.starts_with(b.join("git"))).collect::<Vec<_>>();
        assert!(git(&c).is_empty() && openssl_conf(&c).is_none(), "sem Git nem Apache na bin: nada entra");

        // Git até 2.55: mingw64
        fs::create_dir_all(b.join("git/cmd")).unwrap();
        fs::create_dir_all(b.join("git/mingw64/bin")).unwrap();
        novo(b.join("git/mingw64/ssl/openssl.cnf"));
        assert_eq!(git(&c), [b.join("git").join("cmd"), b.join("git").join("mingw64").join("bin")]);
        assert_eq!(openssl_conf(&c), Some(b.join("git").join("mingw64").join("ssl").join("openssl.cnf")));

        // Git 2.56+: ucrt64 ganha do mingw64 que sobrou
        fs::create_dir_all(b.join("git/ucrt64/bin")).unwrap();
        novo(b.join("git/ucrt64/etc/ssl/openssl.cnf"));
        assert_eq!(git(&c), [b.join("git").join("cmd"), b.join("git").join("ucrt64").join("bin")]);
        assert_eq!(openssl_conf(&c), Some(b.join("git").join("ucrt64").join("etc").join("ssl").join("openssl.cnf")));

        // o do Apache ativo vem antes do Git
        novo(b.join("apache/httpd-2.4/conf/openssl.cnf"));
        assert_eq!(openssl_conf(&c), Some(b.join("apache").join("httpd-2.4").join("conf").join("openssl.cnf")));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn config_quebrada_nao_e_sobrescrita_e_ganha_copia() {
        let h = tmp("cfg-ruim");
        fs::write(h.join("config.json"), "{ quebrado").unwrap();
        let c = load_cfg(&h);
        assert_eq!(c.http_port, Cfg::default().http_port);
        assert_eq!(fs::read_to_string(h.join("config.json")).unwrap(), "{ quebrado");
        assert_eq!(fs::read_to_string(h.join("config.json.bak")).unwrap(), "{ quebrado");
        // salvar grava por cima, sem sobrar o .tmp, e a leitura seguinte volta a valer
        save_cfg(&h, &Cfg { http_port: 8080, ..Cfg::default() }).unwrap();
        assert!(!h.join("config.json.tmp").exists());
        assert_eq!(load_cfg(&h).http_port, 8080);
        // salvo em ANSI: o ã de um byte só não é UTF-8
        let ansi = b"{\"www\":\"C:/S\xe3o\"}";
        fs::write(h.join("config.json"), ansi).unwrap();
        load_cfg(&h);
        assert_eq!(fs::read(h.join("config.json")).unwrap(), ansi);
        assert_eq!(fs::read(h.join("config.json.bak")).unwrap(), ansi);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn sites_usam_public_e_ignoram_nomes_ruins() {
        let h = tmp("sites");
        fs::create_dir_all(h.join("api/public")).unwrap();
        fs::create_dir_all(h.join("simples")).unwrap();
        fs::create_dir_all(h.join("com espaco")).unwrap();
        fs::write(h.join("arquivo.txt"), "x").unwrap();
        let c = Cfg { www: fwd(&h), http_port: 80, https_port: 443, ..Cfg::default() };
        let s = list_sites(&c);
        assert_eq!(s.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["api", "simples"]);
        assert!(s[0].root.ends_with("api/public") && s[1].root.ends_with("simples"));
        assert!(s[0].dir.ends_with("/api"), "Terminal, VS Code e Pasta abrem o projeto, não o public");
        assert_eq!(s[0].url, "http://api.lvh.me");
        assert_eq!(s[0].url_ssl, "https://api.lvh.me");
        let antes = sites_signature(&c);
        fs::create_dir_all(h.join("novo")).unwrap();
        assert_ne!(antes, sites_signature(&c), "pasta nova muda a assinatura (é o que dispara o recarregar sozinho)");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn site_pronto_em_dist_so_vale_quando_public_nao_tem_entrada() {
        let h = tmp("dist");
        let arquivo = |p: &str| {
            let f = h.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "x").unwrap();
        };
        arquivo("astro/public/favicon.svg");
        let c = Cfg { www: fwd(&h), ..Cfg::default() };
        let antes = sites_signature(&c);
        arquivo("astro/dist/index.html");
        assert_ne!(antes, sites_signature(&c), "o build muda a raiz: é o que recarrega o site sozinho");
        arquivo("laravel/public/index.php");
        arquivo("laravel/dist/index.html");
        arquivo("html/public/index.html");
        arquivo("html/dist/index.html");
        arquivo("sem-public/index.php");
        arquivo("sem-public/dist/index.html");
        arquivo("so-assets/public/logo.png");
        let raiz: HashMap<String, String> = list_sites(&c).into_iter().map(|s| (s.name, s.root)).collect();
        assert!(raiz["astro"].ends_with("astro/dist"));
        assert!(raiz["laravel"].ends_with("laravel/public"));
        assert!(raiz["html"].ends_with("html/public"));
        assert!(raiz["sem-public"].ends_with("/sem-public"), "sem public/, continua servindo a pasta do projeto");
        assert!(raiz["so-assets"].ends_with("so-assets/public"), "sem dist/, public/ continua valendo");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn iniciar_guarda_o_log_da_execucao_anterior() {
        let h = tmp("log-anterior");
        let log = h.join("mysql.out");
        fs::write(&log, "motivo da queda").unwrap();
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "echo novo"]);
        lancar(cmd, &log).unwrap().wait().unwrap(); // até o fim: aqui só importam os arquivos
        assert_eq!(fs::read_to_string(log_anterior(&log)).unwrap(), "motivo da queda");
        assert!(fs::read_to_string(&log).unwrap().contains("novo"));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn tail_le_so_o_fim_e_nao_quebra_acento() {
        let h = tmp("tail");
        let f = h.join("a.log");
        assert_eq!(tail_n(&f, 10), "", "arquivo que não existe");
        fs::write(&f, "  curto\n").unwrap();
        assert_eq!(tail_n(&f, 100), "curto", "menor que o limite: vem tudo");
        fs::write(&f, "linha antiga\nlinha nova\n").unwrap();
        assert_eq!(tail_n(&f, 14), "linha nova", "começa em linha inteira");
        // "ção" são 5 bytes: pedir 4 corta no meio do ç, e o resto dele não pode virar lixo
        fs::write(&f, "ação").unwrap();
        assert_eq!(tail_n(&f, 4), "ão");
        // linha única maior que o limite: mantém o fim em vez de sumir com tudo
        fs::write(&f, "x".repeat(500)).unwrap();
        assert_eq!(tail_n(&f, 50), "x".repeat(50));
        // quebra perto do fim: não joga fora quase tudo por causa dela
        fs::write(&f, format!("{}\nfim", "x".repeat(500))).unwrap();
        assert_eq!(tail_n(&f, 50), format!("{}\nfim", "x".repeat(46)));
        // arquivo gigante: só o fim é lido
        let grande = fs::File::create(&f).unwrap();
        grande.set_len(1024 * 1024 * 1024).unwrap();
        drop(grande);
        let mut a = fs::OpenOptions::new().append(true).open(&f).unwrap();
        std::io::Write::write_all(&mut a, b"\nultima linha\n").unwrap();
        drop(a);
        let inicio = Instant::now();
        assert!(tail_n(&f, 64_000).ends_with("ultima linha"));
        assert!(inicio.elapsed() < Duration::from_secs(1), "levou {:?}", inicio.elapsed());
        let _ = fs::remove_dir_all(&h);
    }

    fn porta_sobrando() -> u16 {
        TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
    }

    fn ping_demorado() -> Command {
        let mut cmd = Command::new("ping");
        cmd.args(["-n", "30", "127.0.0.1"]);
        cmd
    }

    // Ocupada nos dois endereços e, depois de solta, livre na hora: também com a conexão antiga ainda fechando, como no
    // servidor que reinicia.
    #[test]
    fn porta_em_uso_e_vista_sem_esperar() {
        for ip in ["127.0.0.1", "0.0.0.0"] {
            let l = TcpListener::bind((ip, 0)).unwrap();
            let porta = l.local_addr().unwrap().port();
            assert!(in_use(porta), "{ip}");
            let cliente = TcpStream::connect(("127.0.0.1", porta)).unwrap();
            drop(l.accept().unwrap());
            drop(l);
            let inicio = Instant::now();
            assert!(!in_use(porta), "{ip}: o cliente ainda está conectado");
            assert!(inicio.elapsed() < Duration::from_millis(200), "{ip}: {:?}", inicio.elapsed());
            drop(cliente);
            assert!(!in_use(porta), "{ip}: a conexão acabou de fechar");
        }
    }

    #[test]
    fn iniciar_espera_a_porta_abrir() {
        let h = tmp("porta");
        let porta = porta_sobrando();
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-Command", &format!("Start-Sleep -Milliseconds 800; $l=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,{porta}); $l.Start(); Start-Sleep 20")]);
        let mut ch = spawn(cmd, &h.join("p.out"), &[porta]).unwrap();
        assert!(porta_aberta(porta), "quando o spawn volta, a porta já atende");
        jobs::encerrar(&mut ch);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn processo_que_morre_esperando_a_porta_vira_erro_na_hora() {
        let h = tmp("morre");
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "echo faltou uma dll & exit 3"]);
        let inicio = Instant::now();
        let e = spawn(cmd, &h.join("p.out"), &[porta_sobrando()]).unwrap_err();
        assert!(e.contains("faltou uma dll"), "{e}");
        assert!(inicio.elapsed() < ESPERA_PORTA / 2, "não espera o limite inteiro");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn limite_estourado_deixa_o_processo_vivo_para_quem_chamou_decidir() {
        let h = tmp("limite");
        let log = h.join("p.out");
        let mut ch = lancar(ping_demorado(), &log).unwrap();
        assert_eq!(esperar(&mut ch, &log, &[porta_sobrando()], Duration::from_millis(300)), Ok(false));
        assert!(ch.try_wait().unwrap().is_none(), "é o caso do MariaDB em recuperação: segue ligado");
        jobs::encerrar(&mut ch);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn segundo_pedido_enquanto_o_primeiro_sobe_nao_faz_nada() {
        let a = App::new(tmp("iniciando"));
        a.iniciando.lock().unwrap().insert("mysql".into());
        assert_eq!(do_start(&a, "mysql"), Ok(()));
        assert!(a.procs.lock().unwrap().is_empty(), "quem está subindo é o 1º pedido");
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    fn quem_para_sozinho_vira_aviso() {
        let a = App::new(tmp("caidos"));
        let sai_com = |codigo: &str| Command::new("cmd").args(["/c", "exit", codigo]).creation_flags(NO_WINDOW).spawn().unwrap();
        for (svc, codigo) in [("mysql", "0"), ("proc:erro", "1"), ("proc:acabou", "0")] {
            let mut ch = sai_com(codigo);
            ch.wait().unwrap();
            a.procs.lock().unwrap().insert(svc.into(), ch);
        }
        for svc in ["mysql", "proc:erro", "proc:acabou"] {
            assert!(!running(&a, svc));
        }
        assert_eq!(*a.caidos.lock().unwrap(), ["mysql", "proc:erro"], "serviço nunca deveria sair; processo do painel só com erro");
        assert!(!running(&a, "mysql"));
        assert_eq!(a.caidos.lock().unwrap().len(), 2, "avisa uma vez só");
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    fn parar_de_proposito_nao_avisa() {
        let a = App::new(tmp("parar"));
        let ch = lancar(ping_demorado(), &a.home.join("p.out")).unwrap();
        a.procs.lock().unwrap().insert("mailpit".into(), ch);
        assert!(running(&a, "mailpit"));
        do_stop(&a, "mailpit");
        assert!(!running(&a, "mailpit"));
        assert!(a.caidos.lock().unwrap().is_empty());
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    fn aviso_de_queda_traz_o_fim_do_log() {
        let a = App::new(tmp("aviso"));
        fs::create_dir_all(a.home.join("logs")).unwrap();
        assert_eq!(aviso_de_queda(&a, "mailpit"), "O Mailpit parou sozinho. Ligue de novo no Painel.", "sem log, só a orientação");
        fs::write(a.home.join("logs/mysql.out"), "InnoDB: disco cheio").unwrap();
        let t = aviso_de_queda(&a, "mysql");
        assert!(t.starts_with("O MariaDB parou sozinho.") && t.ends_with("InnoDB: disco cheio"), "{t}");
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    fn urls_levam_a_porta_quando_nao_e_a_padrao() {
        let h = tmp("portas");
        fs::create_dir_all(h.join("a")).unwrap();
        let c = Cfg { www: fwd(&h), http_port: 8080, https_port: 8443, ..Cfg::default() };
        let s = list_sites(&c);
        assert_eq!(s[0].url, "http://a.lvh.me:8080");
        assert_eq!(s[0].url_ssl, "https://a.lvh.me:8443");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn opcao_do_path_vem_desligada_e_fica_salva() {
        let h = tmp("env-auto");
        assert!(!load_cfg(&h).env_auto, "padrão: NÃO (o Elefante não mexe no PATH)");
        save_cfg(&h, &Cfg { env_auto: true, ..Cfg::default() }).unwrap();
        assert!(load_cfg(&h).env_auto, "continua SIM depois de reabrir");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn terminal_escolhido_ou_o_cmd() {
        let h = tmp("terminal");
        fs::create_dir_all(h.join("git")).unwrap();
        fs::write(h.join("git/git-bash.exe"), "").unwrap();
        let c = |t: &str| Cfg { bin: fwd(&h), terminal: t.into(), ..Cfg::default() };
        assert_eq!(terminal_escolhido(&c("gitbash")), ("gitbash", h.join("git").join("git-bash.exe")), "o Git Bash da bin");
        assert_eq!(terminal_escolhido(&c("powershell")).0, "powershell");
        assert_eq!(terminal_escolhido(&c("cmder")).0, "cmd", "sem bin\\cmder: abre o cmd em vez de dar erro");
        assert_eq!(terminal_escolhido(&c("lixo")).0, "cmd");
        assert_eq!(Cfg::default().terminal, "wt", "instalação nova: Windows Terminal (sem ele, o cmd)");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn url_so_aceita_http_simples() {
        assert!(browse("javascript:alert(1)").is_err());
        assert!(browse("http://a.lvh.me/ & calc").is_err());
        assert!(browse("ftp://x").is_err());
        for ruim in ["http://a.lvh.me/?a=1&calc", "http://a.lvh.me/?a=%PATH%", "http://a.lvh.me/?a=\"b"] {
            assert!(!url_simples(ruim), "{ruim}");
        }
    }

    #[test]
    fn todo_link_da_tela_abre() {
        let links: Vec<&str> = include_str!("../../ui/index.html").split("data-url=\"http").skip(1).filter_map(|r| r.split('"').next()).collect();
        assert!(links.iter().any(|l| l.contains("details.aspx?id=")), "{links:?}");
        for l in links {
            assert!(url_simples(&format!("http{l}")), "http{l}");
        }
    }

    #[test]
    fn config_antiga_com_nginx_marca_o_nginx_e_os_links_usam_a_porta_dele() {
        let h = tmp("cfg-nginx");
        fs::write(h.join("config.json"), "{\"web\":\"nginx\"}").unwrap();
        let c = load_cfg(&h);
        assert_eq!(c.iniciar, Some(["nginx", "mysql", "mailpit"].map(String::from).to_vec()), "o Iniciar sobe o mesmo de antes");
        assert_eq!(portas_dos_links(&c), (8080, 8443), "só o Nginx sobe: os links vão para as portas dele");
        assert_eq!(c.ip("nginx"), "127.0.0.1", "sem escolha salva, escuta só nesta máquina");
        assert_eq!(fs::read_to_string(h.join("config.json")).unwrap(), "{\"web\":\"nginx\"}", "migrar não reescreve o arquivo");
        let padrao = load_cfg(&tmp("cfg-novo"));
        assert_eq!(portas_dos_links(&padrao), (80, 443), "instalação nova: Apache marcado, links na 80");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn salvar_recusa_porta_repetida_e_endereco_fora_da_lista() {
        assert_eq!(validar(&Cfg::default()), Ok(()));
        assert!(validar(&Cfg { nginx_http_port: 80, ..Cfg::default() }).unwrap_err().contains("portas só dele"));
        let mut c = Cfg::default();
        c.escuta.insert("apache".into(), "0.0.0.0".into());
        assert_eq!(validar(&c), Ok(()));
        c.escuta.insert("apache".into(), "0.0.0.0:80\nListen 0.0.0.0".into());
        assert!(validar(&c).is_err(), "o endereço vira linha do httpd.conf: só os da lista");
        assert!(validar(&Cfg { iniciar: Some(vec!["apache".into(), "ftp".into()]), ..Cfg::default() }).is_err());
        assert!(validar(&Cfg { memcached_port: 6379, ..Cfg::default() }).is_err(), "Memcached na porta do Redis");
        assert_eq!(validar(&Cfg { iniciar: Some(vec!["memcached".into()]), ..Cfg::default() }), Ok(()));
    }

    #[test]
    fn apache_acha_as_dlls_das_extensoes_pela_pasta_do_php() {
        let c = Cfg { bin: "C:/elefante/bin".into(), php: "php-8.4.28-Win32-vs17-x64".into(), ..Cfg::default() };
        assert!(path_do_apache(&c).starts_with(r"C:\elefante\bin\php\php-8.4.28-Win32-vs17-x64;"));
        assert_eq!(portas(&c, "memcached"), vec![11211]);
    }

    #[test]
    fn postgres_opcional_com_porta_propria_e_psql_no_fim_do_path() {
        let h = tmp("postgres");
        let mut c = Cfg { bin: fwd(&h.join("bin")), ..Cfg::default() };
        c.iniciar = Some(vec!["mysql".into(), "postgres".into()]);
        assert!(postgres_exe(&c).is_none());
        assert_eq!(marcados(&c), ["mysql"], "marcado sem estar na bin fica de fora do Iniciar ambiente, como o Redis");
        let pg = h.join("bin/postgresql/postgresql-19.0/bin");
        fs::create_dir_all(&pg).unwrap();
        fs::write(pg.join("postgres.exe"), "").unwrap();
        assert_eq!(postgres_exe(&c), Some(pg.join("postgres.exe")), "a pasta pgsql do zip vira a pasta da versão");
        assert_eq!(marcados(&c), ["mysql", "postgres"], "sobe depois do MariaDB, antes dos servidores web");
        // duas versões na bin: os dados só abrem na versão que os criou
        let antiga = h.join("bin/postgresql/postgresql-18.4/bin/postgres.exe");
        fs::create_dir_all(antiga.parent().unwrap()).unwrap();
        fs::write(&antiga, "").unwrap();
        assert_eq!(postgres_dos_dados(&c, &h), postgres_exe(&c), "sem dados ainda: a mais nova");
        fs::create_dir_all(h.join("postgres-data")).unwrap();
        fs::write(h.join("postgres-data/PG_VERSION"), "18\n").unwrap();
        assert_eq!(postgres_dos_dados(&c, &h), Some(antiga));
        fs::write(h.join("postgres-data/PG_VERSION"), "17\n").unwrap();
        assert_eq!(postgres_dos_dados(&c, &h), postgres_exe(&c), "a versão dos dados saiu da bin");
        fs::remove_dir_all(h.join("bin/postgresql/postgresql-18.4")).unwrap();
        assert_eq!(tool_dirs(&c).last(), Some(&pg), "psql e pg_dump no PATH, depois do PHP (as DLLs dele valem antes)");
        assert_eq!(portas(&c, "postgres"), [5432]);
        assert!(c.portas_todas().contains(&5432));
        c.postgres_port = c.mysql_port;
        assert!(validar(&c).is_err(), "porta repetida com o MariaDB");
    }

    #[test]
    fn site_com_php_proprio_roda_no_php_cgi_da_versao_dele() {
        let h = tmp("php-por-site");
        let arquivo = |p: String| {
            let f = h.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "").unwrap();
        };
        let mut c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), ssl: false, ..Cfg::default() };
        arquivo(format!("bin/apache/{}/bin/httpd.exe", c.apache));
        arquivo(format!("bin/php/{}/php8apache2_4.dll", c.php)); // o ativo vai pelo módulo do Apache
        arquivo(format!("bin/php/{}/php-cgi.exe", c.php));
        arquivo("bin/php/php-7.4.33-nts-Win32-vc15-x64/php-cgi.exe".into());
        arquivo("bin/php/php-8.1.31-nts-Win32-vs16-x64/php-cgi.exe".into());
        arquivo(format!("bin/nginx/{}/nginx.exe", c.nginx));
        for s in ["antigo", "outro-antigo", "novo", "padrao", "igual"] {
            arquivo(format!("www/{s}/index.php"));
        }
        c.php_sites.insert("antigo".into(), "php-7.4.33-nts-Win32-vs16-x64".into()); // pasta que não existe: vale o ativo
        assert_eq!(list_sites(&c).iter().find(|s| s.name == "antigo").unwrap().php, "");
        c.php_sites.insert("antigo".into(), "php-7.4.33-nts-Win32-vc15-x64".into());
        c.php_sites.insert("outro-antigo".into(), "php-7.4.33-nts-Win32-vc15-x64".into());
        c.php_sites.insert("novo".into(), "php-8.1.31-nts-Win32-vs16-x64".into());
        c.php_sites.insert("igual".into(), c.php.clone()); // escolheu o próprio ativo: sem php-cgi a mais
        c.php_sites.insert("apagado".into(), "php-8.1.31-nts-Win32-vs16-x64".into()); // site sem pasta: fica de fora

        assert_eq!(php_extras(&c), ["php-7.4.33-nts-Win32-vc15-x64", "php-8.1.31-nts-Win32-vs16-x64"], "uma por versão, os sites dividem");
        let ids = |svc| php_cgis(&c, svc).into_iter().map(|(id, _, p)| (id, p)).collect::<Vec<_>>();
        assert_eq!(ids("nginx"), [("php-cgi".to_string(), PHP_CGI), ("php-cgi:php-7.4.33-nts-Win32-vc15-x64".into(), 9130), ("php-cgi:php-8.1.31-nts-Win32-vs16-x64".into(), 9131)]);
        assert_eq!(ids("apache"), [("php-cgi-apache:php-7.4.33-nts-Win32-vc15-x64".to_string(), 9160), ("php-cgi-apache:php-8.1.31-nts-Win32-vs16-x64".into(), 9161)], "o ativo segue no módulo");
        assert_eq!(log_php_cgi(Path::new("logs"), "php-cgi:php-7.4"), Path::new("logs").join("php-cgi-php-7.4.out"));

        let home = h.join("home");
        let ler = |f: &str| fs::read_to_string(home.join(f)).unwrap();
        apache::write_apache(&home, &c).unwrap();
        nginx::write_nginx(&home, &c).unwrap();
        for (site, ng, ap) in [("antigo", 9130, Some(9160)), ("outro-antigo", 9130, Some(9160)), ("novo", 9131, Some(9161)), ("padrao", PHP_CGI, None), ("igual", PHP_CGI, None)] {
            let n = ler(&format!("nginx/sites/auto.{site}.conf"));
            assert!(n.contains(&format!("fastcgi_pass 127.0.0.1:{ng};")), "{site}: {n}");
            let a = ler(&format!("apache/sites/auto.{site}.conf"));
            assert_eq!(a.contains("SetHandler"), ap.is_some(), "{site}: {a}");
            if let Some(p) = ap {
                assert!(a.contains(&format!("SetHandler \"proxy:fcgi://127.0.0.1:{p}/\"")) && a.contains("ProxyFCGISetEnvIf"), "{a}");
            }
        }
        assert!(ler("apache/httpd.conf").contains("LoadModule php_module"), "o módulo continua para os outros sites");

        // terminal, processos e Preparar: o php da versão do site, também numa pasta de dentro
        let dentro = h.join("www/antigo/app/Http");
        assert_eq!(cfg_da_pasta(&c, &fwd(&dentro)).php, "php-7.4.33-nts-Win32-vc15-x64");
        assert_eq!(cfg_da_pasta(&c, &win_path(&h.join("www/antigo"))).php, "php-7.4.33-nts-Win32-vc15-x64", "barra do Windows também");
        assert_eq!(cfg_da_pasta(&c, &fwd(&h.join("www/antigo-2"))).php, c.php, "pasta com o começo do nome igual não é do site");
        assert_eq!(cfg_da_pasta(&c, &fwd(&h.join("www/padrao"))).php, c.php);

        let antes = sites_signature(&c);
        c.php_sites.remove("novo");
        assert_ne!(antes, sites_signature(&c), "trocar o PHP de um site no config.json recarrega o servidor sozinho");
    }

    #[test]
    fn configuracao_do_usuario_entra_na_conf_e_nunca_e_apagada() {
        let h = tmp("conf-propria");
        let gravar = |p: String, t: &str| {
            let f = h.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, t).unwrap();
        };
        let c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), ssl: false, ..Cfg::default() };
        gravar(format!("bin/apache/{}/bin/httpd.exe", c.apache), "");
        gravar(format!("bin/php/{}/php8apache2_4.dll", c.php), "");
        gravar(format!("bin/nginx/{}/nginx.exe", c.nginx), "");
        gravar("www/loja/index.php".into(), "");
        gravar("www/blog/index.php".into(), "");
        let home = h.join("home");
        let ler = |f: &str| fs::read_to_string(home.join(f)).unwrap();
        let gerar = || {
            apache::write_apache(&home, &c).unwrap();
            nginx::write_nginx(&home, &c).unwrap();
        };
        gerar();
        let gerados = ["apache/httpd.conf", "nginx/nginx.conf", "apache/sites/auto.loja.conf", "nginx/sites/auto.loja.conf"];
        assert!(gerados.iter().all(|f| !ler(f).contains("/extra/")), "sem arquivo do usuário, nada muda");
        assert_eq!(opcoes_do_mysql(&home), "--no-defaults");

        for web in ["apache", "nginx"] {
            gravar(format!("home/{web}/extra/geral.conf"), "# minha");
            gravar(format!("home/{web}/extra/sites/loja.conf"), "# minha");
        }
        gravar("home/mysql/my.ini".into(), "[mysqld]");
        gerar();
        let d = fwd(&home);
        assert!(ler("apache/httpd.conf").ends_with(&format!("Include \"{d}/apache/sites/*.conf\"\nInclude \"{d}/apache/extra/*.conf\"\n")), "por último: vale por cima do gerado");
        assert!(ler("nginx/nginx.conf").ends_with(&format!("  include \"{d}/nginx/sites/*.conf\";\n  include \"{d}/nginx/extra/*.conf\";\n}}\n")));
        assert!(ler("apache/sites/auto.loja.conf").ends_with(&format!("  Include \"{d}/apache/extra/sites/loja.conf\"\n</VirtualHost>\n")));
        let ng = ler("nginx/sites/auto.loja.conf");
        let pos = |t: &str| ng.find(t).unwrap_or_else(|| panic!("{t}: {ng}"));
        assert!(pos("deny all;") < pos("/extra/sites/loja.conf") && pos("/extra/sites/loja.conf") < pos(NAO_SERVIR) && pos(NAO_SERVIR) < pos("location / {"), "depois da regra do .env e antes das outras\n{ng}");
        assert!(!ler("apache/sites/auto.blog.conf").contains("/extra/") && !ler("nginx/sites/auto.blog.conf").contains("/extra/"), "só no site do arquivo");
        assert_eq!(opcoes_do_mysql(&home), format!("--defaults-file={d}/mysql/my.ini"));
        assert_eq!((ler("apache/extra/geral.conf"), ler("nginx/extra/sites/loja.conf")), ("# minha".into(), "# minha".into()));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn adminer_so_no_localhost_e_so_desta_maquina() {
        let h = tmp("painel-banco"); // o nome não pode ter "adminer": o caminho da www entra na conf
        let arquivo = |p: String| {
            let f = h.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "").unwrap();
        };
        let mut c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), ssl: false, ..Cfg::default() };
        c.escuta.insert("apache".into(), "0.0.0.0".into()); // aberto na rede: o Adminer continua só aqui
        arquivo(format!("bin/apache/{}/bin/httpd.exe", c.apache));
        arquivo(format!("bin/php/{}/php8apache2_4.dll", c.php));
        arquivo(format!("bin/nginx/{}/nginx.exe", c.nginx));
        arquivo("www/loja/index.php".into());
        let home = h.join("home");
        let ler = |f: &str| fs::read_to_string(home.join(f)).unwrap();
        let gerar = |c: &Cfg| {
            apache::write_apache(&home, c).unwrap();
            nginx::write_nginx(&home, c).unwrap();
        };
        gerar(&c);
        assert!(!ler("apache/sites/00-default.conf").contains("adminer") && !ler("nginx/sites/00-default.conf").contains("adminer"), "sem o Adminer na bin, nada");

        arquivo("bin/adminer/index.php".into());
        gerar(&c);
        let d = format!("{}/adminer", c.bin);
        let ap = ler("apache/sites/00-default.conf");
        let host = r#"Require expr "%{HTTP_HOST} =~ /^(localhost|127\.0\.0\.1|\[::1\])(:[0-9]+)?$/i""#;
        assert!(ap.contains(&format!("  Alias /adminer \"{d}\"\n  <Directory \"{d}\">\n    <RequireAll>\n      Require local\n      {host}\n    </RequireAll>\n  </Directory>\n</VirtualHost>")), "{ap}");
        let ng = ler("nginx/sites/00-default.conf");
        let host = r#"if ($host !~* "^(localhost|127\.0\.0\.1|\[::1\])$") { return 403; }"#;
        assert!(ng.contains("location ^~ /adminer/ {") && ng.contains(&format!("alias \"{d}/\";")) && ng.contains("allow 127.0.0.1;\n    allow ::1;\n    deny all;"), "{ng}");
        assert!(ng.contains(&format!("deny all;\n    {host}\n    location ~ \\.php$ {{\n      {host}\n")), "o nome do host conferido também no .php, que não herda o return\n{ng}");
        assert!(ng.contains("fastcgi_param SCRIPT_FILENAME $request_filename;"), "{ng}");
        assert!(!ler("apache/sites/auto.loja.conf").contains("adminer") && !ler("nginx/sites/auto.loja.conf").contains("adminer"), "nos projetos, /adminer é do projeto");
        let _ = fs::remove_dir_all(&h);
    }

    // O ngrok entra pelo 127.0.0.1: com a lista no site, uma pasta sem index mostraria os arquivos na internet.
    #[test]
    fn so_o_localhost_lista_os_arquivos_das_pastas() {
        let h = tmp("lista-de-arquivos");
        let c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), ssl: false, ..Cfg::default() };
        fs::create_dir_all(h.join("www/loja")).unwrap();
        for f in [format!("bin/apache/{}/bin/httpd.exe", c.apache), format!("bin/php/{}/php8apache2_4.dll", c.php), format!("bin/nginx/{}/nginx.exe", c.nginx)] {
            fs::create_dir_all(h.join(&f).parent().unwrap()).unwrap();
            fs::write(h.join(f), "").unwrap();
        }
        let home = h.join("home");
        apache::write_apache(&home, &c).unwrap();
        nginx::write_nginx(&home, &c).unwrap();
        let ler = |f: &str| fs::read_to_string(home.join(f)).unwrap();
        assert!(ler("apache/sites/00-default.conf").contains("Options Indexes FollowSymLinks"));
        assert!(ler("nginx/sites/00-default.conf").contains("autoindex on;"));
        assert!(ler("apache/sites/auto.loja.conf").contains("Options FollowSymLinks"));
        assert!(ler("nginx/sites/auto.loja.conf").contains("autoindex off;"));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn apache_e_nginx_escutam_no_endereco_e_nas_portas_de_cada_um() {
        let h = tmp("listen");
        let arquivo = |p: String| {
            let f = h.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "").unwrap();
        };
        let mut c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), ssl: false, ..Cfg::default() };
        c.escuta.insert("apache".into(), "0.0.0.0".into());
        arquivo(format!("bin/apache/{}/bin/httpd.exe", c.apache));
        arquivo(format!("bin/php/{}/php8apache2_4.dll", c.php));
        arquivo(format!("bin/nginx/{}/nginx.exe", c.nginx));
        let home = h.join("home");
        let ap = fs::read_to_string(apache::write_apache(&home, &c).unwrap()).unwrap();
        assert!(ap.contains("Listen 0.0.0.0:80\n"), "{ap}");
        nginx::write_nginx(&home, &c).unwrap();
        let ng = fs::read_to_string(home.join("nginx/sites/00-default.conf")).unwrap();
        assert!(ng.contains("listen 127.0.0.1:8080 default_server;"), "Nginx sem escolha: só esta máquina, na porta dele\n{ng}");
        assert!(ng.contains("autoindex on;"), "só nesta máquina, lista os arquivos\n{ng}");
        assert!(ap.contains("<LocationMatch \"/\\.(?!well-known)\">\n  Require all denied"), ".env e .git nunca saem\n{ap}");
        assert!(ap.contains("<FilesMatch \"^\\.\">") && ap.contains("<LocationMatch \"~[0-9]\">"), "nem pelo nome curto do Windows\n{ap}");
        assert!(ap.contains(&format!("<FilesMatch \"(?i){NAO_SERVIR}\">")) && ng.contains(&format!("location ~* \"{NAO_SERVIR}\" {{")), "log, banco e chave também não\n{ap}{ng}");
        let vh = fs::read_to_string(home.join("apache/sites/00-default.conf")).unwrap();
        assert!(vh.contains("Options FollowSymLinks") && !vh.contains("Indexes"), "na rede, sem lista de arquivos\n{vh}");
        c.escuta.insert("nginx".into(), "0.0.0.0".into());
        nginx::write_nginx(&home, &c).unwrap();
        assert!(fs::read_to_string(home.join("nginx/sites/00-default.conf")).unwrap().contains("autoindex off;"));

        c.escuta.insert("mailpit".into(), "0.0.0.0".into());
        assert_eq!(c.ip_porta("mailpit", c.mailpit_smtp_port), "0.0.0.0", "o SMTP vai para a rede");
        assert_eq!(c.ip_porta("mailpit", c.mailpit_web_port), "127.0.0.1", "a tela, sem senha, fica só aqui");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn proxy_repassa_com_websocket_e_a_pasta_ganha_no_nome_repetido() {
        let h = tmp("proxy");
        let arquivo = |p: String| {
            let f = h.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "").unwrap();
        };
        let mut c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), ssl: false, ..Cfg::default() };
        arquivo(format!("bin/apache/{}/bin/httpd.exe", c.apache));
        arquivo(format!("bin/apache/{}/modules/mod_proxy_wstunnel.so", c.apache));
        arquivo(format!("bin/php/{}/php8apache2_4.dll", c.php));
        arquivo(format!("bin/nginx/{}/nginx.exe", c.nginx));
        arquivo("www/loja/index.php".into());
        c.proxies.insert("front".into(), 5173);
        c.proxies.insert("loja".into(), 3000); // pasta com o mesmo nome: a pasta ganha
        c.proxies.insert("ruim\"\nx".into(), 4000); // config.json editado à mão: nome que quebraria a conf
        let nomes: Vec<String> = list_proxies(&c).into_iter().map(|p| p.name).collect();
        assert_eq!(nomes, ["front"]);
        assert_eq!(nomes_dos_sites(&c), ["loja", "front"], "certificado e hosts levam o proxy");
        let home = h.join("home");
        let ap = fs::read_to_string(apache::write_apache(&home, &c).unwrap()).unwrap();
        assert!(ap.contains("mod_proxy_wstunnel.so"), "{ap}");
        let vh = fs::read_to_string(home.join("apache/sites/proxy.front.conf")).unwrap();
        assert!(vh.contains("ServerName front.lvh.me") && vh.contains("ProxyPass / http://127.0.0.1:5173/"), "{vh}");
        assert!(vh.contains("RewriteRule ^/(.*) ws://127.0.0.1:5173/$1 [P,L]"), "WebSocket do HMR\n{vh}");
        assert!(vh.contains("<Location \"/\">\n    Require all granted"), "/node_modules/.vite/ passa: quem responde é o servidor de desenvolvimento\n{vh}");
        assert!(!home.join("apache/sites/proxy.loja.conf").exists());
        nginx::write_nginx(&home, &c).unwrap();
        let ng = fs::read_to_string(home.join("nginx/sites/proxy.front.conf")).unwrap();
        assert!(ng.contains("server_name front.lvh.me;") && ng.contains("proxy_pass http://127.0.0.1:5173;") && ng.contains("proxy_set_header Upgrade $http_upgrade;"), "{ng}");
        assert!(fs::read_to_string(home.join("nginx/nginx.conf")).unwrap().contains("map $http_upgrade $connection_upgrade"));
        let antes = sites_signature(&c);
        c.proxies.insert("front".into(), 5174);
        assert_ne!(antes, sites_signature(&c), "trocar a porta recarrega o servidor web sozinho");
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    #[ignore = "confere a conf com o Apache e o Nginx da C:/elefante/bin (só -t, sem abrir porta): rode `cargo test proxy_real -- --ignored`"]
    fn proxy_real_apache_e_nginx_aceitam_a_conf() {
        let bin = Path::new("C:/elefante/bin");
        let h = tmp("proxy-real");
        let mut c = Cfg { bin: fwd(bin), www: fwd(&h.join("www")), ssl: false, ..Cfg::default() };
        c.proxies.insert("front".into(), 5173);
        let home = h.join("home");
        for ap in fs::read_dir(bin.join("apache")).unwrap().flatten() {
            c.apache = ap.file_name().to_string_lossy().into();
            let conf = apache::write_apache(&home, &c).unwrap();
            let r = Command::new(ap.path().join("bin/httpd.exe")).arg("-t").arg("-f").arg(&conf).output().unwrap();
            assert!(r.status.success(), "{}: {}", c.apache, String::from_utf8_lossy(&r.stderr));
        }
        nginx::write_nginx(&home, &c).unwrap();
        let r = Command::new(bin.join("nginx").join(&c.nginx).join("nginx.exe"))
            .arg("-t")
            .arg("-p")
            .arg(format!("{}/", fwd(&home.join("nginx"))))
            .arg("-c")
            .arg(fwd(&home.join("nginx/nginx.conf")))
            .arg("-e")
            .arg(fwd(&home.join("logs/nginx-error.log")))
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let _ = fs::remove_dir_all(&h);
    }

    // Código da resposta e corpo de um GET em 127.0.0.1, com o Host escolhido.
    fn pedir(porta: u16, host: &str, caminho: &str) -> (u16, String) {
        use std::io::Write;
        let mut s = TcpStream::connect(("127.0.0.1", porta)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        write!(s, "GET {caminho} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
        let mut b = Vec::new();
        s.read_to_end(&mut b).unwrap();
        let t = String::from_utf8_lossy(&b).into_owned();
        (t.split_whitespace().nth(1).unwrap().parse().unwrap(), t)
    }

    // App de teste com a C:/elefante/bin, dados e www numa pasta nova e portas livres.
    fn app_real(nome: &str) -> (App, Cfg) {
        let h = tmp(nome);
        let c = Cfg {
            bin: "C:/elefante/bin".into(),
            www: fwd(&h.join("www")),
            apache: menu::versions(Path::new("C:/elefante/bin/apache")).pop().unwrap(),
            php: menu::versions(Path::new("C:/elefante/bin/php")).into_iter().rfind(|v| v.starts_with("php-8.4")).unwrap(),
            http_port: porta_sobrando(),
            https_port: porta_sobrando(),
            nginx_http_port: porta_sobrando(),
            nginx_https_port: porta_sobrando(),
            mysql_port: porta_sobrando(),
            ..Cfg::default()
        };
        fs::create_dir_all(h.join("www/loja")).unwrap();
        fs::write(h.join("www/loja/composer.json"), "segredo-do-projeto").unwrap();
        fs::write(h.join("www/loja/.env"), "segredo-do-projeto").unwrap();
        fs::write(h.join("www/loja/.htaccess"), "Require all granted\nRewriteEngine On\nRewriteRule ^nada$ - [L]\n").unwrap(); // o do projeto não abre nada
        fs::write(h.join("www/loja/lento.php"), "<?php touch(__DIR__.'/filho-'.getmypid()); for ($i = 0; $i < 100 && count(glob(__DIR__.'/filho-*')) < 4; $i++) usleep(100000); echo $i < 100 ? 'PRONTO' : 'SOZINHO';").unwrap(); // só responde com 4 php-cgi atendendo ao mesmo tempo
        save_cfg(&h, &c).unwrap();
        (App::new(h), c)
    }

    fn so_nome_local_abre_o_site_padrao(porta: u16, https: u16) {
        for host in ["evil.example", "evil.example:80", "localhost.evil.example", "1.2.3.4.evil.example", "naoexiste.lvh.me"] {
            for caminho in ["/", "/loja/composer.json", "/loja/lento.php"] {
                let (codigo, t) = pedir(porta, host, caminho);
                assert!(codigo == 403 && !t.contains("segredo-do-projeto") && !t.contains("loja"), "{host}{caminho}: {t}");
            }
        }
        for host in ["localhost", "LOCALHOST:8080", "127.0.0.1", "[::1]:80", "192.168.0.10:8080", "meu-pc", "lvh.me"] {
            let (codigo, t) = pedir(porta, host, "/loja/composer.json");
            assert!(codigo == 200 && t.contains("segredo-do-projeto"), "{host}: {t}");
        }
        assert_eq!(pedir(porta, "loja.lvh.me", "/composer.json").0, 200, "o site pelo endereço dele");
        assert_eq!(pedir(porta, "localhost", "/loja/.env").0, 403, "o .env segue barrado no site padrão");
        for (host, abre) in [("evil.example", false), ("naoexiste.lvh.me", false), ("localhost", true)] {
            // pelo --resolve o nome vai também no TLS, como no navegador
            let url = format!("https://{host}:{https}/loja/composer.json");
            let r = Command::new("curl.exe").args(["-sk", "-m", "30", "-w", " %{http_code}", "--resolve", &format!("{host}:{https}:127.0.0.1"), &url]).output().unwrap();
            let t = String::from_utf8_lossy(&r.stdout);
            assert!(t.ends_with(if abre { " 200" } else { " 403" }) && t.contains("segredo-do-projeto") == abre, "{host} no HTTPS: {t}");
        }
    }

    #[test]
    #[ignore = "sobe o Apache da C:/elefante/bin em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_apache_recusa_nome_de_fora() {
        let (a, c) = app_real("real-apache");
        do_start(&a, "apache").unwrap();
        so_nome_local_abre_o_site_padrao(c.http_port, c.https_port);
        do_stop(&a, "apache");
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    #[ignore = "sobe o Apache e o Nginx da C:/elefante/bin em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_log_banco_e_chave_do_projeto_nao_saem() {
        let (a, c) = app_real("real-sensiveis");
        let loja = Path::new(&c.www).join("loja");
        fs::create_dir_all(loja.join("storage")).unwrap();
        let barrados = ["laravel.log", "LARAVEL2.LOG", "banco.sqlite", "banco.sqlite3", "banco.sqlite-wal", "oauth-private.key", "site.pem", "nota.pfx", "nota.p12", "acesso.ppk", "producao.env"];
        for f in barrados.iter().chain(&["foto.txt", "catalogo.html"]) {
            fs::write(loja.join("storage").join(f), "segredo-do-projeto").unwrap();
        }
        fs::write(loja.join("index.php"), "<?php echo 'ROTA';").unwrap();
        fs::write(loja.join("config.php"), "<?php $senha = 'segredo-do-projeto';").unwrap();
        fs::write(loja.join(".htaccess"), "Require all granted\nRewriteEngine On\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteRule ^ index.php [L]\n").unwrap();
        let mut vazou = Vec::new();
        let mut rodar = |web: &str, versao: &str, porta: u16, libera: &str| {
            do_start(&a, web).unwrap();
            for (host, base) in [("loja.lvh.me", "/storage"), ("localhost", "/loja/storage")] {
                for f in barrados {
                    let (codigo, t) = pedir(porta, host, &format!("{base}/{f}"));
                    if codigo != 403 || t.contains("segredo-do-projeto") {
                        vazou.push(format!("{versao} {host} {f}: {codigo}"));
                    }
                }
                // jeitos de chegar ao mesmo arquivo no Windows
                for f in ["Laravel.Log", "laravel%2Elog", "laravel.log.", "laravel.log%20", "laravel.log::$DATA", "laravel.log/", "BANCO~1.SQL", "OAUTH-~1.KEY"] {
                    let (codigo, t) = pedir(porta, host, &format!("{base}/{f}"));
                    if t.contains("segredo-do-projeto") {
                        vazou.push(format!("{versao} {host} {f}: {codigo}"));
                    }
                }
                assert_eq!(pedir(porta, host, &format!("{base}/foto.txt")).0, 200, "{versao}: o resto do site abre");
                assert_eq!(pedir(porta, host, &format!("{base}/catalogo.html")).0, 200, "{versao}: o resto do site abre");
            }
            for rota in ["/relatorio.log", "/exportar/relatorio.log"] {
                let (codigo, t) = pedir(porta, "loja.lvh.me", rota);
                assert!(codigo == 200 && t.contains("ROTA"), "{versao}: {rota} sem arquivo é rota do projeto\n{t}");
            }
            for f in ["/config.php.", "/config.php%20", "/config.PHP"] {
                let (codigo, t) = pedir(porta, "loja.lvh.me", f);
                if t.contains("segredo-do-projeto") {
                    vazou.push(format!("{versao} {f}: {codigo}"));
                }
            }
            do_stop(&a, web);

            let site = a.home.join(web).join("extra/sites/loja.conf");
            fs::create_dir_all(site.parent().unwrap()).unwrap();
            fs::write(&site, libera).unwrap();
            do_start(&a, web).unwrap();
            assert_eq!(pedir(porta, "loja.lvh.me", "/storage/laravel.log").0, 200, "{versao}: o usuário libera no arquivo do site");
            do_stop(&a, web);
            fs::remove_file(&site).unwrap();
        };
        for versao in menu::versions(Path::new("C:/elefante/bin/apache")) {
            save_cfg(&a.home, &Cfg { apache: versao.clone(), ..c.clone() }).unwrap();
            rodar("apache", &versao, c.http_port, "<FilesMatch \"\\.log$\">\n  Require all granted\n</FilesMatch>\n");
        }
        rodar("nginx", "nginx", c.nginx_http_port, "location ~ \\.log$ { }\n");
        let _ = fs::remove_dir_all(&a.home);
        assert!(vazou.is_empty(), "{}", vazou.join("\n"));
    }

    #[test]
    #[ignore = "sobe o Apache e o Nginx da C:/elefante/bin em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_erro_na_conf_do_usuario_nao_derruba_o_servidor() {
        let (a, c) = app_real("real-conf-propria");
        for (web, porta, geral, certo, errado) in [
            ("apache", c.http_port, "Timeout 90\n", "Redirect 410 /ola\n", "DiretivaErrada 1\n"),
            ("nginx", c.nginx_http_port, "gzip on;\n", "location = /ola { return 410; }\n", "location / { return 410; }\n"),
        ] {
            let site = a.home.join(web).join("extra/sites/loja.conf");
            fs::create_dir_all(site.parent().unwrap()).unwrap();
            do_start(&a, web).unwrap();
            assert_eq!(pedir(porta, "loja.lvh.me", "/ola").0, 404, "{web}: ainda sem o arquivo");
            let pid = || a.procs.lock().unwrap()[web].id();

            fs::write(a.home.join(web).join("extra/geral.conf"), geral).unwrap();
            fs::write(&site, certo).unwrap();
            let antes = pid();
            do_reload(&a).unwrap();
            assert_ne!(pid(), antes, "{web}: reiniciou");
            assert_eq!(pedir(porta, "loja.lvh.me", "/ola").0, 410, "{web}: a regra do site vale");
            assert_ne!(pedir(porta, "localhost", "/ola").0, 410, "{web}: e só nele");

            fs::write(&site, errado).unwrap();
            let antes = pid();
            let e = do_reload(&a).unwrap_err();
            assert!(e.contains("loja.conf") && e.contains("segue no ar"), "{web}: {e}");
            assert_eq!(pid(), antes, "{web}: o mesmo processo segue no ar");
            assert_eq!(pedir(porta, "loja.lvh.me", "/ola").0, 410, "{web}: com a configuração de antes");
            do_stop(&a, web);
        }
        let _ = fs::remove_dir_all(&a.home);
    }

    // Com muita mudança por gravar, o MariaDB leva mais de 5 s para fechar: encerrado antes, ele abriria recuperando dados.
    #[test]
    #[ignore = "sobe um MariaDB descartável em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_mariadb_com_muito_a_gravar_desliga_direito() {
        let (a, c) = app_real("real-desligar");
        let c = Cfg { mysql: menu::versions(Path::new("C:/elefante/bin/mysql")).pop().unwrap(), ..c };
        save_cfg(&a.home, &c).unwrap();
        fs::create_dir_all(a.home.join("mysql")).unwrap();
        fs::write(a.home.join("mysql/my.ini"), "[mysqld]\ninnodb_buffer_pool_size=1G\ninnodb_fast_shutdown=0\n").unwrap();
        do_start(&a, "mysql").unwrap();
        let q = "CREATE DATABASE t; CREATE TABLE t.t (id INT PRIMARY KEY, a INT, b CHAR(100), KEY (a), KEY (b)) SELECT seq id, seq a, seq b FROM t.seq_1_to_1500000; DELETE FROM t.t WHERE id > 1";
        let r = Command::new(Path::new(&c.bin).join("mysql").join(&c.mysql).join("bin/mysql.exe"))
            .args(["--no-defaults", "-uroot", "-h127.0.0.1", &format!("-P{}", c.mysql_port), "-e", q])
            .output()
            .unwrap();
        let inicio = Instant::now();
        do_stop(&a, "mysql");
        let levou = inicio.elapsed();
        let log = fs::read_to_string(a.home.join("logs/mysql.out")).unwrap();
        let _ = fs::remove_dir_all(&a.home);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        println!("desligou em {levou:?}");
        assert!(levou > Duration::from_secs(5), "rápido demais ({levou:?}): o teste não provou a espera");
        assert!(log.contains("Shutdown complete"), "encerrado à força em {levou:?}:\n{log}");
    }

    #[test]
    #[ignore = "sobe um MariaDB descartável em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_mariadb_le_o_my_ini_do_usuario() {
        let (a, c) = app_real("real-my-ini");
        let c = Cfg { mysql: menu::versions(Path::new("C:/elefante/bin/mysql")).pop().unwrap(), ..c };
        save_cfg(&a.home, &c).unwrap();
        fs::create_dir_all(a.home.join("mysql")).unwrap();
        fs::write(a.home.join("mysql/my.ini"), "[mysqld]\nmax_connections=77\nport=1\n").unwrap();
        do_start(&a, "mysql").unwrap();
        let r = Command::new(Path::new(&c.bin).join("mysql").join(&c.mysql).join("bin/mysql.exe"))
            .args(["--no-defaults", "-uroot", "-h127.0.0.1", &format!("-P{}", c.mysql_port), "-N", "-e", "select @@max_connections, @@port"])
            .output()
            .unwrap();
        do_stop(&a, "mysql");
        assert_eq!(String::from_utf8_lossy(&r.stdout).trim(), format!("77\t{}", c.mysql_port), "o arquivo vale, e a porta segue a do Elefante\n{}", String::from_utf8_lossy(&r.stderr));

        fs::write(a.home.join("mysql/my.ini"), "[mysqld]\nopcao_errada=1\n").unwrap();
        let e = do_start(&a, "mysql").unwrap_err();
        assert!(e.contains("opcao_errada"), "{e}");
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    #[ignore = "sobe o Mailpit da C:/elefante/bin em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_mailpit_recusa_nome_de_fora() {
        let h = tmp("real-mailpit");
        let c = Cfg { bin: "C:/elefante/bin".into(), mailpit_smtp_port: porta_sobrando(), mailpit_web_port: porta_sobrando(), ..Cfg::default() };
        save_cfg(&h, &c).unwrap();
        let a = App::new(h.clone());
        do_start(&a, "mailpit").unwrap();
        let url = format!("http://127.0.0.1:{}/api/v1/info", c.mailpit_web_port);
        let pedir = |host: &str| extras::run_text("curl.exe", &["-s", "-m", "10", "-o", "NUL", "-w", "%{http_code}", "-H", &format!("Host: {host}"), &url]);
        let r = ["localhost", &format!("127.0.0.1:{}", c.mailpit_web_port), "evil.example"].map(pedir);
        do_stop(&a, "mailpit");
        assert_eq!(r, ["200", "200", "403"]);
        let _ = fs::remove_dir_all(&h);
    }

    // Parar o Redis grava as chaves: encerrado à força, ele só teria as do último salvamento automático.
    #[test]
    #[ignore = "sobe o Redis da C:/elefante/bin em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_redis_parado_guarda_as_ultimas_chaves() {
        let h = tmp("real-redis");
        let c = Cfg { bin: "C:/elefante/bin".into(), redis_port: porta_sobrando(), ..Cfg::default() };
        save_cfg(&h, &c).unwrap();
        let a = App::new(h.clone());
        let cli = redis_exe(&c).unwrap().with_file_name("redis-cli.exe").to_string_lossy().to_string();
        let redis = |args: &[&str]| extras::run_text(&cli, &[&["-p", &c.redis_port.to_string()], args].concat()).trim().to_string();
        do_start(&a, "redis").unwrap();
        let gravou = redis(&["set", "fila", "pedido"]);
        do_stop(&a, "redis");
        do_start(&a, "redis").unwrap();
        let leu = redis(&["get", "fila"]);
        do_stop(&a, "redis");
        assert_eq!((gravou.as_str(), leu.as_str(), in_use(c.redis_port)), ("OK", "pedido", false));
        let _ = fs::remove_dir_all(&h);
    }

    // PHP que demora mais que os 60 s padrão do Apache, como num breakpoint do Xdebug, e envio acima dos 64 MB.
    #[test]
    #[ignore = "sobe o Apache e o Nginx da C:/elefante/bin e leva 1 min: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_php_lento_e_envio_grande_passam() {
        let (a, c) = app_real("real-limites");
        let c = Cfg { php: menu::versions(Path::new("C:/elefante/bin/php")).into_iter().find(|v| v.contains("-nts-")).unwrap(), ssl: false, ..c }; // NTS: o Apache usa o php-cgi
        save_cfg(&a.home, &c).unwrap();
        fs::write(a.home.join("www/loja/demora.php"), "<?php set_time_limit(0); sleep(65); echo 'PRONTO';").unwrap();
        fs::write(a.home.join("www/loja/envio.php"), "<?php echo 'RECEBEU ', $_SERVER['CONTENT_LENGTH'];").unwrap();
        fs::write(a.home.join("grande"), vec![b'x'; 70 << 20]).unwrap();
        do_start(&a, "apache").unwrap();
        do_start(&a, "nginx").unwrap();
        let curl = |porta: u16, args: &[&str], pagina: &str| {
            let url = format!("http://127.0.0.1:{porta}/{pagina}");
            extras::run_text("curl.exe", &[&["-s", "-m", "120", "-w", " %{http_code}", "-H", "Host: loja.lvh.me"], args, &[url.as_str()]].concat())
        };
        let corpo = format!("@{}", fwd(&a.home.join("grande")));
        let envio = curl(c.nginx_http_port, &["-X", "POST", "-H", "Content-Type: application/octet-stream", "--data-binary", &corpo], "envio.php");
        let demora = curl(c.http_port, &[], "demora.php");
        do_stop(&a, "nginx");
        do_stop(&a, "apache");
        assert_eq!((envio.as_str(), demora.as_str()), ("RECEBEU 73400320 200", "PRONTO 200"));
        let _ = fs::remove_dir_all(&a.home);
    }

    // Conta do Windows com acento: a pasta de dados do app fica dentro dela.
    #[test]
    #[ignore = "sobe o Nginx da C:/elefante/bin em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_nginx_abre_numa_pasta_com_acento() {
        let (a, c) = app_real("José Ação");
        let r = do_start(&a, "nginx");
        let codigo = r.is_ok().then(|| pedir(c.nginx_http_port, "loja.lvh.me", "/composer.json").0);
        do_stop(&a, "nginx");
        assert_eq!((r, codigo), (Ok(()), Some(200)));
        assert!(a.home.join("logs/nginx-error.log").is_file());
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    #[ignore = "sobe o Nginx da C:/elefante/bin em porta livre: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_nginx_recusa_nome_de_fora_e_o_php_atende_varios_juntos() {
        let (a, c) = app_real("real-nginx");
        do_start(&a, "nginx").unwrap();
        so_nome_local_abre_o_site_padrao(c.nginx_http_port, c.nginx_https_port);
        let pedidos: Vec<_> = (0..4).map(|_| thread::spawn(move || pedir(c.nginx_http_port, "loja.lvh.me", "/lento.php"))).collect();
        for p in pedidos {
            let (codigo, t) = p.join().unwrap();
            assert!(codigo == 200 && t.contains("PRONTO"), "{t}");
        }
        let filhos: Vec<String> = fs::read_dir(a.home.join("www/loja")).unwrap().flatten().filter_map(|e| Some(e.file_name().to_str()?.strip_prefix("filho-")?.to_string())).collect();
        assert_eq!(filhos.len(), 4);
        let vivo = |pid: &String| extras::run_text("tasklist", &["/NH", "/FI", &format!("PID eq {pid}")]).contains("php-cgi");
        assert!(filhos.iter().all(vivo));
        do_stop(&a, "nginx");
        assert!(!filhos.iter().any(vivo), "parar o Nginx encerra os filhos do php-cgi");
        assert!(!in_use(PHP_CGI), "parar o Nginx encerra o php-cgi e os filhos dele");
        let _ = fs::remove_dir_all(&a.home);
    }

    #[test]
    fn apache_roda_o_php_5_7_e_8_pelo_modulo_e_a_nts_pelo_php_cgi() {
        let h = tmp("modulo");
        let arquivo = |p: &str| {
            let f = h.join("bin").join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, "").unwrap();
        };
        arquivo("apache/httpd/bin/httpd.exe");
        for (pasta, p) in [("php-5.6.40-Win32-vc11-x64", "php5"), ("php-7.4.33-Win32-vc15-x64", "php7"), ("php-8.4.28-Win32-vs17-x64", "php8")] {
            arquivo(&format!("php/{pasta}/{p}apache2_4.dll"));
            arquivo(&format!("php/{pasta}/{p}ts.dll"));
        }
        arquivo("php/php-8.4.28-nts-Win32-vs17-x64/php-cgi.exe");
        let c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), apache: "httpd".into(), ssl: false, ..Cfg::default() };
        for (pasta, nome, p) in [("php-5.6.40-Win32-vc11-x64", "php5_module", "php5"), ("php-7.4.33-Win32-vc15-x64", "php7_module", "php7"), ("php-8.4.28-Win32-vs17-x64", "php_module", "php8")] {
            let c = Cfg { php: pasta.into(), ..c.clone() };
            assert!(!apache::usa_fastcgi(&c), "{pasta} tem o módulo: o Apache não sobe php-cgi");
            let conf = fs::read_to_string(apache::write_apache(&h.join("home"), &c).unwrap()).unwrap();
            assert!(conf.contains(&format!("LoadFile \"{}/php/{pasta}/{p}ts.dll\"", c.bin)), "{conf}");
            assert!(conf.contains(&format!("LoadModule {nome} \"{}/php/{pasta}/{p}apache2_4.dll\"", c.bin)), "{conf}");
            assert!(!conf.contains("proxy:fcgi"), "{conf}");
        }
        let nts = Cfg { php: "php-8.4.28-nts-Win32-vs17-x64".into(), ..c.clone() };
        assert!(apache::usa_fastcgi(&nts));
        let conf = fs::read_to_string(apache::write_apache(&h.join("home"), &nts).unwrap()).unwrap();
        assert!(conf.contains(&format!("SetHandler \"proxy:fcgi://127.0.0.1:{PHP_CGI_APACHE}/\"")), "a barra do fim evita o C: grudar na porta\n{conf}");
        assert!(conf.contains("ProxyFCGISetEnvIf") && !conf.contains("LoadModule php"), "{conf}");
        assert_eq!(php_cgi("apache"), Some(("php-cgi-apache", PHP_CGI_APACHE, PHP_CGI_SITES_APACHE)), "porta própria: parar um servidor não derruba o PHP do outro");
        assert_ne!(php_cgi("nginx").unwrap().1, PHP_CGI_APACHE);
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn php_vc11_no_apache_vs_vai_pelo_php_cgi() {
        let h = tmp("vc11");
        let arquivo = |p: &str, txt: &str| {
            let f = h.join("bin").join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, txt).unwrap();
        };
        let importa = "MZ...KERNEL32.dll\0MSVCR110.dll\0"; // o nome vem em maiúsculas nos binários reais
        arquivo("php/php-5.6.40-Win32-vc11-x64/php5apache2_4.dll", importa);
        arquivo("php/php-5.6.40-Win32-vc11-x64/php5ts.dll", importa);
        arquivo("php/php-8.4.28-Win32-vs17-x64/php8apache2_4.dll", "MZ...VCRUNTIME140.dll\0");
        arquivo("apache/httpd-2.4.66-VS17/bin/libhttpd.dll", "MZ...VCRUNTIME140.dll\0");
        arquivo("apache/meu-apache-antigo/bin/libhttpd.dll", importa); // VC11 com a pasta renomeada
        let c = |php: &str, apache: &str| Cfg { bin: fwd(&h.join("bin")), php: php.into(), apache: apache.into(), ..Cfg::default() };
        let (php5, php8) = ("php-5.6.40-Win32-vc11-x64", "php-8.4.28-Win32-vs17-x64");
        assert!(apache::usa_fastcgi(&c(php5, "httpd-2.4.66-VS17")), "módulo VC11 não carrega no Apache VS17");
        assert!(!apache::usa_fastcgi(&c(php5, "meu-apache-antigo")), "VC11 com VC11: módulo");
        assert!(apache::usa_fastcgi(&c(php8, "meu-apache-antigo")), "módulo VS17 não carrega no Apache VC11");
        assert!(!apache::usa_fastcgi(&c(php8, "httpd-2.4.66-VS17")));
        let _ = fs::remove_dir_all(&h);
    }
}
