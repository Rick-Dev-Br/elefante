// Utilidades do sistema: dono de uma porta, Visual C++, iniciar com o Windows, logs, arquivo hosts.
use super::*;

pub fn run_text(prog: &str, args: &[&str]) -> String {
    Command::new(prog)
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

// ---- log do próprio Elefante (logs/elefante.log): abertura, serviços, quedas e os erros mostrados na tela ----

#[repr(C)]
#[derive(Default)]
struct SystemTime {
    ano: u16,
    mes: u16,
    dia_da_semana: u16,
    dia: u16,
    hora: u16,
    minuto: u16,
    segundo: u16,
    ms: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(t: *mut SystemTime);
}

// aaaa-mm-dd hh:mm:ss na hora local do Windows
fn agora() -> String {
    let mut t = SystemTime::default();
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.ano, t.mes, t.dia, t.hora, t.minuto, t.segundo)
}

// Acrescenta uma linha. Passou de 1 MB: o arquivo vira elefante.log.anterior e recomeça. Falha ao gravar é
// ignorada: o log serve ao suporte e nunca derruba o que estava sendo feito.
pub fn registrar(home: &Path, msg: &str) {
    use std::io::Write;
    static TRAVA: Mutex<()> = Mutex::new(()); // serviço caindo e erro da tela ao mesmo tempo: uma linha inteira por vez
    let _t = TRAVA.lock().unwrap_or_else(|e| e.into_inner());
    let logs = home.join("logs");
    let f = logs.join("elefante.log");
    if fs::metadata(&f).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = fs::rename(&f, logs.join("elefante.log.anterior"));
    }
    let _ = fs::create_dir_all(&logs);
    if let Ok(mut a) = fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = writeln!(a, "{} {}", agora(), msg.trim_end().replace('\n', "\n    "));
    }
}

// Os erros que a tela mostra (o Rust já registra os que ele mesmo manda para a tela, em menu::erro).
#[tauri::command(async)]
pub fn registrar_erro(st: State<App>, msg: String) {
    registrar(&st.home, &format!("aviso de erro na tela: {}", msg.chars().take(4000).collect::<String>()));
}

// ---- atualização do Elefante: Releases do GitHub, conferidas pela chave pública do tauri.conf.json ----

// Sem a chave pública (plugins.updater.pubkey) a assinatura não tem como ser conferida: o aviso nem aparece.
fn updater_com_chave(app: &AppHandle) -> bool {
    app.config().plugins.0.get("updater").and_then(|u| u["pubkey"].as_str()).is_some_and(|k| !k.trim().is_empty())
}

#[derive(Serialize)]
pub struct Atualizacao {
    versao: String,
}

// Versão nova publicada, ou nada (sem internet ou sem versão nova, o aviso só não aparece).
#[tauri::command]
pub async fn atualizacao_ver(app: AppHandle) -> Option<Atualizacao> {
    use tauri_plugin_updater::UpdaterExt;
    if !updater_com_chave(&app) {
        return None;
    }
    let u = app.updater().ok()?.check().await.ok()??;
    Some(Atualizacao { versao: u.version })
}

// Baixa e confere a assinatura com tudo no ar; só então para os serviços (o MariaDB desliga direito) e roda o
// instalador, que fecha o Elefante e abre a versão nova.
#[tauri::command]
pub async fn atualizacao_instalar(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    let home = app.state::<App>().home.clone();
    let falhou = |e: tauri_plugin_updater::Error| {
        registrar(&home, &format!("atualização: {e}"));
        "A atualização ficou sem concluir agora. Confira a internet e tente de novo em alguns minutos.".to_string()
    };
    let u = app.updater().map_err(&falhou)?.check().await.map_err(&falhou)?.ok_or("O Elefante já está na versão mais nova.")?;
    let pacote = u.download(|_, _| {}, || {}).await.map_err(&falhou)?;
    let a = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let st = a.state::<App>();
        procs::stop_all(&st);
        for s in SERVICES {
            do_stop(&st, s);
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    registrar(&home, &format!("instalando o Elefante {}", u.version));
    u.install(pacote).map_err(|e| {
        registrar(&home, &format!("atualização: {e}"));
        "O instalador da versão nova não abriu, e os serviços ficaram parados. Ligue-os de novo no Painel e tente a atualização outra vez.".to_string()
    })?;
    app.restart()
}

// Data/hora p/ nomes de pasta de backup (aaaammdd-hhmmss).
pub fn stamp() -> String {
    let t = run_text("powershell", &["-NoProfile", "-Command", "Get-Date -Format yyyyMMdd-HHmmss"]);
    let t = t.trim();
    if t.is_empty() { "backup".to_string() } else { t.to_string() }
}

// ---- quem está usando uma porta ----

#[derive(Serialize, Clone)]
pub struct Owner {
    pub name: String,
    pub pid: u32,
    pub exe: String,
}

// Lê a saída do `netstat -ano -p TCP`. Escuta = endereço remoto termina em ":0" (independe do idioma do Windows).
pub fn parse_netstat(txt: &str, port: u16) -> Option<u32> {
    let suf = format!(":{port}");
    txt.lines().find_map(|l| {
        let c: Vec<&str> = l.split_whitespace().collect();
        if c.len() >= 5 && c[0] == "TCP" && c[1].ends_with(&suf) && c[2].ends_with(":0") {
            c[4].parse().ok()
        } else {
            None
        }
    })
}

pub fn port_owner(port: u16) -> Option<Owner> {
    let pid = parse_netstat(&run_text("netstat", &["-ano", "-p", "TCP"]), port)?;
    let exe = run_text(
        "powershell",
        &["-NoProfile", "-Command", &format!("(Get-CimInstance Win32_Process -Filter 'ProcessId={pid}').ExecutablePath")],
    )
    .trim()
    .to_string();
    let name = if exe.is_empty() {
        // processos protegidos não mostram o caminho: pega o nome pelo tasklist ("nome.exe","pid",...)
        let t = run_text("tasklist", &["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
        t.trim().trim_start_matches('"').split('"').next().unwrap_or("?").to_string()
    } else {
        Path::new(&exe).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    };
    Some(Owner { name, pid, exe })
}

#[tauri::command(async)]
pub fn porta_dono(port: u16) -> Option<Owner> {
    port_owner(port)
}

// Encerra o programa que ocupa uma das portas do Elefante. Só aceita as portas do Elefante e nunca processos do Windows.
#[tauri::command(async)]
pub fn encerrar_dono_porta(st: State<App>, port: u16) -> Result<String, String> {
    let c = load_cfg(&st.home);
    if !c.portas_todas().contains(&port) {
        return Err("Essa porta não é uma das portas do Elefante.".into());
    }
    let o = port_owner(port).ok_or("Ninguém está usando essa porta agora.")?;
    let protegidos = ["system", "svchost.exe", "services.exe", "lsass.exe", "wininit.exe", "csrss.exe", "smss.exe", "winlogon.exe", "elefante.exe"];
    if o.pid <= 4 || protegidos.contains(&o.name.to_lowercase().as_str()) {
        return Err(format!("{} é um processo do Windows ou do próprio Elefante e não deve ser encerrado por aqui.", o.name));
    }
    let _ = Command::new("taskkill").args(["/PID", &o.pid.to_string(), "/T", "/F"]).creation_flags(NO_WINDOW).status();
    thread::sleep(Duration::from_millis(800));
    if port_owner(port).is_some() {
        return Err(format!("Não consegui encerrar {} (PID {}).", o.name, o.pid));
    }
    Ok(format!("{} (PID {}) encerrado. A porta {port} está livre.", o.name, o.pid))
}

// ---- Visual C++ 2015-2022 (x64): Apache, PHP e MariaDB precisam ----

#[tauri::command(async)]
pub fn vcredist_ok() -> bool {
    run_text("reg", &["query", r"HKLM\SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64", "/v", "Installed"]).contains("0x1")
}

// localhost/adminer no servidor web que estiver ligado (o Apache primeiro). Tela Bancos e bandeja.
pub fn adminer_url(st: &App) -> Result<String, String> {
    let c = load_cfg(&st.home);
    if !Path::new(&c.bin).join("adminer").join("index.php").is_file() {
        return Err("O Adminer ainda não está na bin. Instale em Ajustes → Componentes e abra de novo.".into());
    }
    let porta = if let Some(c) = no_ar(st, "apache") {
        c.http_port
    } else if let Some(c) = no_ar(st, "nginx") {
        c.nginx_http_port
    } else {
        return Err("O Adminer abre pelo Apache ou pelo Nginx. Ligue um deles no Painel e abra de novo.".into());
    };
    Ok(format!("http://localhost:{porta}/adminer/"))
}

#[tauri::command(async)]
pub fn adminer_abrir(st: State<App>) -> Result<(), String> {
    browse(&adminer_url(&st)?)
}

// O PHP 5.5/5.6 e o Apache VC11 precisam do Visual C++ 2012 (msvcr110.dll), que o 2015-2022 não cobre.
// true = o PHP ou o Apache ativo precisa dele e o Windows não tem a DLL (é o arquivo que o Windows procura ao abrir).
#[tauri::command(async)]
pub fn vc2012_falta(st: State<App>) -> bool {
    vc2012_falta_em(&load_cfg(&st.home))
}

fn vc2012_falta_em(c: &Cfg) -> bool {
    let b = Path::new(&c.bin);
    let precisa = apache::vc11(&b.join("php").join(&c.php).join("php.exe")) || apache::vc11(&b.join("apache").join(&c.apache).join("bin").join("libhttpd.dll"));
    let system32 = Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("System32");
    precisa && !system32.join("msvcr110.dll").exists()
}

// ---- diagnóstico num clique: o que costuma travar o ambiente, cada um com o que fazer ----

#[derive(Serialize)]
pub struct ItemDiag {
    titulo: &'static str,
    ok: bool,
    detalhe: String,
}

fn item_diag(titulo: &'static str, problemas: Vec<String>, tudo_certo: &str) -> ItemDiag {
    let ok = problemas.is_empty();
    ItemDiag { titulo, ok, detalhe: if ok { tudo_certo.to_string() } else { problemas.join("\n") } }
}

pub fn nome_do_servico(svc: &'static str) -> &'static str {
    match svc {
        "mysql" => "MariaDB",
        "postgres" => "PostgreSQL",
        "apache" => "Apache",
        "nginx" => "Nginx",
        "redis" => "Redis",
        "memcached" => "Memcached",
        "mailpit" => "Mailpit",
        x => x,
    }
}

#[tauri::command(async)]
pub fn diagnostico(st: State<App>) -> Vec<ItemDiag> {
    let c = load_cfg(&st.home);
    let b = Path::new(&c.bin);
    let mut v = Vec::new();

    let cfg = if CONFIG_ILEGIVEL.load(Ordering::Relaxed) {
        vec!["O config.json ficou ilegível e valem os valores padrão. Confira os Ajustes e salve (a cópia do arquivo está em config.json.bak).".to_string()]
    } else {
        vec![]
    };
    v.push(item_diag("Configuração", cfg, "O config.json foi lido."));

    let pastas = [("bin", &c.bin), ("dos sites", &c.www)]
        .into_iter()
        .filter(|(_, d)| !Path::new(d).is_dir())
        .map(|(nome, d)| format!("A pasta {nome} ({d}) não existe. Confira o caminho em Ajustes."))
        .collect();
    v.push(item_diag("Pastas", pastas, "A bin e a pasta dos sites estão no lugar."));

    let versoes = [
        ("PHP", true, b.join("php").join(&c.php).join("php.exe"), &c.php),
        ("Apache", c.sobe("apache"), b.join("apache").join(&c.apache).join("bin/httpd.exe"), &c.apache),
        ("Nginx", c.sobe("nginx"), b.join("nginx").join(&c.nginx).join("nginx.exe"), &c.nginx),
        ("MariaDB", c.sobe("mysql"), b.join("mysql").join(&c.mysql).join("bin/mysqld.exe"), &c.mysql),
    ]
    .into_iter()
    .filter(|(_, usa, exe, _)| *usa && !exe.is_file())
    .map(|(nome, _, _, ver)| format!("O {nome} {ver} saiu da bin. Escolha outra versão em Ajustes ou instale em Componentes."))
    .collect();
    v.push(item_diag("Versões ativas", versoes, "O PHP e os serviços marcados para iniciar estão instalados."));

    let mut vc = vec![];
    if !vcredist_ok() {
        vc.push("Falta o Visual C++ 2015-2022 (x64), que o Apache, o PHP e o MariaDB usam. Baixe pelo aviso do Painel.".to_string());
    }
    if vc2012_falta_em(&c) {
        vc.push("O PHP ou o Apache ativo usa o Visual C++ 2012, que falta no Windows. Baixe pelo aviso do Painel.".to_string());
    }
    v.push(item_diag("Visual C++", vc, "O Visual C++ que as versões ativas usam está instalado."));

    // só de quem está parado: a porta de um serviço no ar é dele mesmo
    let mut ocupadas = vec![];
    for svc in marcados(&c) {
        if running(&st, svc) {
            continue;
        }
        for porta in portas(&c, svc).into_iter().filter(|&p| in_use(p)) {
            let quem = port_owner(porta).map_or_else(String::new, |o| format!(" pelo {} (PID {})", o.name, o.pid));
            ocupadas.push(format!("A porta {porta} do {} está ocupada{quem}. Feche esse programa ou troque a porta em Ajustes.", nome_do_servico(svc)));
        }
    }
    v.push(item_diag("Portas", ocupadas, "As portas dos serviços marcados para iniciar estão livres."));

    let falta = hosts_faltando_em(&ler_hosts(), &enderecos_dos_sites(&c));
    let hosts = if falta.is_empty() {
        vec![]
    } else {
        let botao = if falta.len() == 1 { "Abrir 1 site sem internet".to_string() } else { format!("Abrir {} sites sem internet", falta.len()) };
        vec![format!("{} site(s) só abrem com internet. Use o botão \"{botao}\" na tela Sites.", falta.len())]
    };
    v.push(item_diag("Sites sem internet", hosts, "Todos os sites abrem sem internet."));

    let path = if envpath::faltando(&c).is_empty() {
        vec![]
    } else {
        vec!["O PATH do Windows está sem as versões ativas: fora do Terminal do Elefante, o php, o composer e o node podem ser outros. Use \"Recarregar agora\" em Ajustes → PATH do Windows.".to_string()]
    };
    v.push(item_diag("PATH do Windows", path, "O PATH do Windows aponta para as versões ativas."));

    if c.ssl {
        let https = if ssl_trusted() {
            vec![]
        } else {
            vec!["O Windows ainda não confia no certificado do Elefante, e o navegador avisa \"não seguro\". Use o botão \"Confiar no HTTPS\" na tela Sites.".to_string()]
        };
        v.push(item_diag("Certificado HTTPS", https, "O Windows confia no certificado do Elefante."));
    }
    v
}

// ---- iniciar com o Windows (chave Run do usuário; abre só na bandeja) ----

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[tauri::command(async)]
pub fn get_autostart() -> bool {
    Command::new("reg").args(["query", RUN_KEY, "/v", "Elefante"]).creation_flags(NO_WINDOW).output().map(|o| o.status.success()).unwrap_or(false)
}

#[tauri::command(async)]
pub fn set_autostart(on: bool) -> Result<(), String> {
    let out = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Command::new("reg")
            .args(["add", RUN_KEY, "/v", "Elefante", "/t", "REG_SZ", "/d", &format!("\"{}\" --minimizado", exe.display()), "/f"])
            .creation_flags(NO_WINDOW)
            .output()
    } else {
        Command::new("reg").args(["delete", RUN_KEY, "/v", "Elefante", "/f"]).creation_flags(NO_WINDOW).output()
    };
    let o = out.map_err(|e| e.to_string())?;
    // apagar uma entrada que não existe não é erro
    if o.status.success() || !on { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
}

// ---- sites sem internet: *.lvh.me depende de DNS externo; uma linha no hosts resolve sem rede ----

fn arquivo_hosts() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32\\drivers\\etc\\hosts")
}

fn ler_hosts() -> String {
    String::from_utf8_lossy(&fs::read(arquivo_hosts()).unwrap_or_default()).to_string()
}

// Endereços da lista que o hosts ainda não tem. Sem diferenciar maiúsculas; linha comentada não conta.
fn hosts_faltando_em(hosts: &str, enderecos: &[String]) -> Vec<String> {
    let tem: HashSet<String> = hosts
        .lines()
        .flat_map(|l| l.split('#').next().unwrap_or("").split_whitespace().skip(1))
        .map(str::to_ascii_lowercase)
        .collect();
    enderecos.iter().filter(|e| !tem.contains(&e.to_ascii_lowercase())).cloned().collect()
}

fn enderecos_dos_sites(c: &Cfg) -> Vec<String> {
    nomes_dos_sites(c).into_iter().map(|n| format!("{n}.{}", c.domain)).collect()
}

// Texto que entra no fim do hosts. Sem quebra no fim do arquivo atual, a 1ª linha nova grudaria na última dele.
fn linhas_novas(hosts: &str, falta: &[String]) -> String {
    let inicio = if hosts.is_empty() || hosts.ends_with('\n') { "" } else { "\r\n" };
    inicio.to_string() + &falta.iter().map(|e| format!("127.0.0.1      {e} #elefante\r\n")).collect::<String>()
}

#[tauri::command(async)]
pub fn hosts_faltando(st: State<App>) -> Vec<String> {
    hosts_faltando_em(&ler_hosts(), &enderecos_dos_sites(&load_cfg(&st.home)))
}

// Só acrescenta: linhas de outros programas ficam como estão. O Windows pede administrador.
#[tauri::command(async)]
pub fn hosts_completar(st: State<App>) -> Result<String, String> {
    let hosts = ler_hosts();
    let falta = hosts_faltando_em(&hosts, &enderecos_dos_sites(&load_cfg(&st.home)));
    if falta.is_empty() {
        return Ok("Todos os sites já abrem sem internet.".into());
    }
    // O serviço de DNS do Windows pode estar lendo o arquivo nesse instante: tenta algumas vezes.
    let script = format!(
        "$f = {}; $t = {}\nfor ($i = 0; ; $i++) {{ try {{ [IO.File]::AppendAllText($f, $t, [Text.Encoding]::ASCII); break }} catch {{ if ($i -ge 4) {{ throw }}; Start-Sleep -Milliseconds 300 }} }}",
        firewall::ps_str(&arquivo_hosts().to_string_lossy()),
        firewall::ps_str(&linhas_novas(&hosts, &falta)),
    );
    firewall::ps_admin(&script)?;
    Ok(format!("{} site(s) agora abrem sem internet: {}", falta.len(), falta.join(", ")))
}

// ---- logs dentro do app ----

// Caminho do log de erros do PHP, lido do php.ini ativo (cada instalação pode ter o seu).
fn php_log(c: &Cfg, home: &Path) -> PathBuf {
    let ini = Path::new(&c.bin).join("php").join(&c.php).join("php.ini");
    fs::read_to_string(ini)
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.trim_start().starts_with("error_log") && !l.trim_start().starts_with(';'))
                .and_then(|l| l.split_once('=').map(|(_, v)| v.trim().trim_matches('"').to_string()))
        })
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("logs/php_errors.log"))
}

// Log do Laravel de um projeto: o laravel*.log mais recente (o canal daily cria um por dia).
pub fn laravel_log(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir.join("storage/logs"))
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("laravel") && n.ends_with(".log")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

fn caminho_do_log(st: &App, c: &Cfg, name: &str) -> Result<PathBuf, String> {
    let l = st.home.join("logs");
    Ok(match name {
        "apache-error" | "apache-access" | "nginx-error" | "nginx-access" => l.join(format!("{name}.log")),
        "mysql" => l.join("mysql.out"),
        "postgres" => l.join("postgres.out"),
        "redis" => l.join("redis.out"),
        "memcached" => l.join("memcached.out"),
        "mysql-lentas" => l.join("mysql-lentas.log"),
        "mysql-consultas" => l.join("mysql-consultas.log"),
        "mailpit" => l.join("mailpit.out"),
        "elefante" => l.join("elefante.log"),
        "php" => php_log(c, &st.home),
        x if x.starts_with("proc:") => l.join(format!("proc-{}.log", &x[5..].replace(|ch: char| !ch.is_ascii_alphanumeric(), ""))),
        x if x.starts_with("site:") => {
            // o nome vem da tela: só vale site da lista, nunca um caminho
            let s = list_sites(c).into_iter().find(|s| s.name == x[5..]).ok_or("Esse site saiu da lista. Atualize a tela e tente de novo.")?;
            laravel_log(Path::new(&s.dir)).ok_or("O log deste projeto aparece aqui depois que o Laravel escrever o primeiro.")?
        }
        _ => return Err("Log desconhecido.".into()),
    })
}

#[tauri::command(async)]
pub fn log_tail(st: State<App>, name: String, anterior: bool) -> Result<String, String> {
    const LIMITE: usize = 64_000; // um stack trace do Laravel passa fácil de 12 KB
    let c = load_cfg(&st.home);
    let f = caminho_do_log(&st, &c, &name)?;
    if anterior {
        let f = log_anterior(&f);
        return if f.exists() { Ok(tail_n(&f, LIMITE)) } else { Err("A execução anterior aparece aqui depois que o serviço reiniciar uma vez.".into()) };
    }
    if !f.exists() {
        return Err(match name.as_str() {
            "mysql-lentas" | "mysql-consultas" => "As consultas aparecem aqui depois que você ligar o registro no botão ao lado.".to_string(),
            _ => format!("Ainda não existe: {}", fwd(&f)),
        });
    }
    Ok(tail_n(&f, LIMITE))
}

#[derive(Serialize)]
pub struct ProcNome {
    id: String,
    nome: String,
}

#[derive(Serialize)]
pub struct LogLista {
    sites: Vec<String>,
    procs: Vec<ProcNome>,
}

// O que entra na lista da tela de Logs além dos logs fixos: projetos com log do Laravel e processos do painel.
#[tauri::command(async)]
pub fn log_lista(st: State<App>) -> LogLista {
    let c = load_cfg(&st.home);
    LogLista {
        sites: list_sites(&c).into_iter().filter(|s| laravel_log(Path::new(&s.dir)).is_some()).map(|s| s.name).collect(),
        procs: procs::load(&st.home).into_iter().map(|p| ProcNome { id: p.id, nome: p.name }).collect(),
    }
}

#[tauri::command(async)]
pub fn log_limpar(st: State<App>, name: String) -> Result<(), String> {
    let f = caminho_do_log(&st, &load_cfg(&st.home), &name)?;
    if !f.exists() {
        return Ok(());
    }
    fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&f)
        .map(|_| ())
        .map_err(|e| format!("Esse log está em uso agora ({e}). Pare o serviço e limpe de novo."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_do_elefante_tem_data_e_recomeca_depois_de_1_mb() {
        let h = std::env::temp_dir().join(format!("elefante-teste-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        registrar(&h, "apache iniciado");
        registrar(&h, "erro\ncom duas linhas\n");
        let t = fs::read_to_string(h.join("logs/elefante.log")).unwrap();
        let l: Vec<&str> = t.lines().collect();
        assert_eq!(l.len(), 3);
        assert!(l[0].ends_with(" apache iniciado") && l[0].as_bytes()[4] == b'-' && l[0].as_bytes()[10] == b' ', "{}", l[0]);
        assert_eq!(l[2], "    com duas linhas", "a 2ª linha de uma mensagem fica recuada, sem a data");
        fs::write(h.join("logs/elefante.log"), vec![b'x'; 1_000_001]).unwrap();
        registrar(&h, "depois do corte");
        assert_eq!(fs::metadata(h.join("logs/elefante.log.anterior")).unwrap().len(), 1_000_001);
        assert!(fs::read_to_string(h.join("logs/elefante.log")).unwrap().ends_with(" depois do corte\n"));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn hosts_so_acrescenta_o_que_falta() {
        let sites = ["Portifolio.lvh.me", "novo.lvh.me", "comentado.lvh.me", "outro.lvh.me", "sigv.lvh.me"].map(String::from);
        let hosts = "# 127.0.0.1 falso.lvh.me\r\n127.0.0.1      portifolio.lvh.me     #outro programa\r\n#127.0.0.1 comentado.lvh.me\r\n10.0.0.5 a.lvh.me outro.lvh.me\r\n127.0.0.1 sigv.lvh.me";
        let falta = hosts_faltando_em(hosts, &sites);
        assert_eq!(falta, ["novo.lvh.me", "comentado.lvh.me"], "maiúscula não importa, comentado conta como faltando, outro IP é escolha de quem pôs");
        assert_eq!(linhas_novas(hosts, &falta), "\r\n127.0.0.1      novo.lvh.me #elefante\r\n127.0.0.1      comentado.lvh.me #elefante\r\n", "sem quebra no fim do arquivo, começa com uma");
        assert!(linhas_novas("x\n", &falta).starts_with("127.0.0.1"));
        assert!(hosts_faltando_em("", &[]).is_empty());
    }

    #[test]
    fn log_do_laravel_e_o_mais_recente() {
        let d = std::env::temp_dir().join(format!("elefante-teste-laravel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        assert!(laravel_log(&d).is_none(), "sem pasta de logs");
        let logs = d.join("storage/logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join(".gitignore"), "*").unwrap();
        assert!(laravel_log(&d).is_none(), "só vale laravel*.log");
        fs::write(logs.join("laravel-2026-11-07.log"), "x").unwrap();
        thread::sleep(Duration::from_millis(30));
        fs::write(logs.join("laravel-2026-11-08.log"), "x").unwrap();
        assert!(laravel_log(&d).unwrap().ends_with("laravel-2026-11-08.log"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn netstat_acha_o_pid_de_quem_escuta() {
        let txt = "  Proto  Endereço local   Endereço externo   Estado   PID\n\
  TCP    0.0.0.0:80       0.0.0.0:0          LISTENING  4321\n\
  TCP    127.0.0.1:3306   0.0.0.0:0          LISTENING  777\n\
  TCP    [::]:443         [::]:0             LISTENING  4321\n\
  TCP    127.0.0.1:50000  127.0.0.1:80       ESTABLISHED 999\n";
        assert_eq!(parse_netstat(txt, 80), Some(4321));
        assert_eq!(parse_netstat(txt, 3306), Some(777));
        assert_eq!(parse_netstat(txt, 443), Some(4321));
        assert_eq!(parse_netstat(txt, 8080), None);
        // ":80" não pode casar com ":8080" nem com conexões estabelecidas
        let so_8080 = "  TCP    0.0.0.0:8080     0.0.0.0:0          LISTENING  5\n";
        assert_eq!(parse_netstat(so_8080, 80), None);
    }
}
