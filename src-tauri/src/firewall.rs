// Bloqueio de rede por executável no Firewall do Windows, de dois jeitos:
// - Simulação ("sem internet"): o Elefante escolhe os executáveis em uso (o PHP como módulo roda dentro do httpd.exe) e
//   bloqueia a saída por um tempo. Um pedido de administrador só: o PowerShell elevado cria as regras, espera o prazo, a
//   ordem de liberar ou o Elefante fechar, e apaga as regras.
// - Regra fixa: vale para UM caminho de .exe (uma versão específica) e UMA direção, até ser desligada ou removida. Trocar
//   a versão ativa no Elefante não move nenhuma regra: ela continua presa ao .exe escolhido, mesmo que ele suma.
// As regras ficam no próprio Firewall, no grupo "Elefante" e com Name "Elefante-<id>": só essas são lidas ou alteradas,
// regras externas nunca. Ler não precisa de admin; mudar pede elevação (UAC).
// Obs.: o Firewall do Windows não filtra 127.0.0.1, então os sites locais continuam abrindo.
use super::*;
use std::{ffi::c_void, net::{IpAddr, Ipv4Addr, ToSocketAddrs}};

const GRUPO: &str = "Elefante";
const SIMULACAO: &str = "Elefante-sim-";
// Tudo o que não é rede local: ficam de fora 10/8, 100.64/10 (VPN), 127/8, 169.254/16, 172.16/12, 192.168/16 e multicast.
const INTERNET: [&str; 8] = [
    "1.0.0.0-9.255.255.255", "11.0.0.0-100.63.255.255", "100.128.0.0-126.255.255.255", "128.0.0.0-169.253.255.255",
    "169.255.0.0-172.15.255.255", "172.32.0.0-192.167.255.255", "192.169.0.0-223.255.255.255", "2000::/3",
];

// (nome, pasta em <bin>, executáveis dentro da pasta da versão): os mesmos caminhos que o Elefante usa pra rodar.
const FERRAMENTAS: [(&str, &str, &[&str]); 7] = [
    ("Apache", "apache", &["bin/httpd.exe"]),
    ("Nginx", "nginx", &["nginx.exe"]),
    ("PHP", "php", &["php.exe", "php-cgi.exe"]),
    ("MariaDB", "mysql", &["bin/mysqld.exe"]),
    ("PostgreSQL", "postgresql", &["bin/postgres.exe"]),
    ("Node.js", "nodejs", &["node.exe"]),
    ("Python", "python", &["python.exe"]),
];

static TRAVA: Mutex<()> = Mutex::new(()); // uma alteração (e um UAC) por vez

#[derive(Serialize)]
pub struct Exe {
    ferramenta: String,
    versao: String,
    exe: String,
    ativa: Option<bool>, // None = executável personalizado (fora das versões do Elefante)
}

#[derive(Serialize)]
pub struct Regra {
    id: String,
    #[serde(flatten)]
    alvo: Exe,
    dir: String, // "in" | "out"
    ligada: bool,
    existe: bool,   // o .exe ainda está no caminho da regra
    alterada: bool, // a ação foi mudada por fora (não é mais Block)
    alcance: &'static str, // tudo | internet | endereco
    endereco: String,      // só no alcance "endereco"
}

// Versão ativa como o resto do Elefante decide: config.json; Node = a mesma do terminal.
fn ativa(c: &Cfg, pasta: &str) -> Option<String> {
    match pasta {
        "apache" => Some(c.apache.clone()),
        "nginx" => Some(c.nginx.clone()),
        "php" => Some(c.php.clone()),
        "mysql" => Some(c.mysql.clone()),
        "nodejs" => node_dir(c).map(|d| d.file_name().unwrap_or_default().to_string_lossy().to_string()),
        _ => None, // Python: o Elefante não escolhe versão
    }
}

// Executáveis de todas as versões instaladas (as mesmas pastas que o menu da bandeja lista).
fn descobrir(c: &Cfg) -> Vec<Exe> {
    let b = Path::new(&c.bin);
    let mut v = Vec::new();
    for (nome, pasta, exes) in FERRAMENTAS {
        let at = ativa(c, pasta);
        for ver in menu::versions(&b.join(pasta)) {
            for x in exes {
                let p = b.join(pasta).join(&ver).join(x);
                if p.is_file() {
                    v.push(Exe { ferramenta: nome.into(), ativa: Some(at.as_deref() == Some(ver.as_str())), versao: ver.clone(), exe: win_path(&p) });
                }
            }
        }
    }
    v
}

// Ferramenta e versão pelo caminho (<bin>\<pasta>\<versão>\<exe>), mesmo que a versão já tenha sido apagada.
fn identificar(c: &Cfg, exe: &str) -> Exe {
    let w = win_path(Path::new(exe.trim()));
    let base = path_key(&c.bin) + "\\";
    if path_key(&w).starts_with(&base) {
        if let [pasta, ver, x] = w[base.len()..].splitn(3, '\\').collect::<Vec<_>>()[..] {
            if let Some((nome, dir, _)) = FERRAMENTAS.iter().find(|(_, d, exes)| pasta.eq_ignore_ascii_case(d) && exes.iter().any(|e| path_key(e) == path_key(x))) {
                let on = ativa(c, dir).is_some_and(|a| a.eq_ignore_ascii_case(ver));
                return Exe { ferramenta: nome.to_string(), versao: ver.to_string(), exe: w.clone(), ativa: Some(on) };
            }
        }
    }
    Exe { ferramenta: "Personalizado".into(), versao: String::new(), exe: w, ativa: None }
}

fn validar_exe(exe: &str) -> Result<String, String> {
    let p = Path::new(exe.trim());
    let ok = p.is_absolute()
        && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        && !p.components().any(|c| c == std::path::Component::ParentDir)
        && !exe.chars().any(char::is_control);
    if !ok {
        return Err("Informe o caminho completo de um .exe (ex.: C:\\pasta\\programa.exe).".into());
    }
    if !p.is_file() {
        return Err(format!("Executável não encontrado: {}", win_path(p)));
    }
    Ok(win_path(p))
}

fn direcao(d: &str) -> Result<&'static str, String> {
    match d {
        "in" => Ok("Inbound"),
        "out" => Ok("Outbound"),
        _ => Err("Direção inválida.".into()),
    }
}

fn sentido(d: &str) -> &'static str {
    if d == "in" { "entrada" } else { "saída" }
}

fn quem(e: &Exe) -> String {
    match e.ativa {
        None => e.exe.clone(),
        Some(_) => format!("{} {} ({})", e.ferramenta, e.versao, Path::new(&e.exe).file_name().unwrap_or_default().to_string_lossy()),
    }
}

// ---- PowerShell (cmdlets oficiais do Firewall: New/Set/Enable/Disable/Remove-NetFirewallRule) ----

// Texto entre aspas simples; as 5 aspas simples que o PowerShell reconhece são dobradas (nada é interpretado).
pub fn ps_str(s: &str) -> String {
    let mut o = String::from("'");
    for ch in s.chars() {
        if "'‘’‚‛".contains(ch) {
            o.push(ch);
        }
        o.push(ch);
    }
    o + "'"
}

// -EncodedCommand (base64 do UTF-16LE): o script não passa por nenhuma regra de aspas da linha de comando.
fn encoded(script: &str) -> String {
    b64(&script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>())
}

pub fn b64(bytes: &[u8]) -> String {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for ch in bytes.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= ch.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

pub fn ps(script: &str) -> Result<String, String> {
    let s = format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=New-Object Text.UTF8Encoding $false\n\
         try {{\n{script}\n}} catch {{ [Console]::Error.WriteLine($_.Exception.Message); exit 1 }}"
    );
    let o = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encoded(&s)])
        .creation_flags(NO_WINDOW)
        .output()
        .map_err(|e| format!("powershell: {e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

// Roda como administrador (o Windows mostra o UAC) e espera. O processo elevado não devolve a saída,
// então o erro dele volta por um arquivo temporário.
pub fn ps_admin(script: &str) -> Result<(), String> {
    let err = std::env::temp_dir().join(format!("elefante-firewall-{}.txt", std::process::id()));
    let _ = fs::remove_file(&err);
    let dentro = format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'\n\
         try {{\n{script}\n}} catch {{ [IO.File]::WriteAllText({}, $_.Exception.Message); exit 1 }}",
        ps_str(&err.to_string_lossy())
    );
    let r = ps(&format!(
        "$p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden \
         -ArgumentList '-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand','{}'\nexit $p.ExitCode",
        encoded(&dentro)
    ));
    let msg = fs::read_to_string(&err).ok();
    let _ = fs::remove_file(&err);
    match (r, msg) {
        (Ok(_), _) => Ok(()),
        (Err(_), Some(m)) => Err(format!("O Windows recusou: {}", m.trim())),
        (Err(e), None) => Err(format!("Precisa de permissão de administrador (o pedido do Windows foi cancelado ou negado).\n{e}")),
    }
}

// ---- leitura: direto do registro, onde o Firewall guarda as regras (formato no MS-GPFAS, "Firewall Rule Grammar") ----
// Os cmdlets levam segundos para responder o mesmo, e o status pergunta a cada 2 s.

const HKLM: isize = 0x8000_0002u32 as i32 as isize;
const REGRAS: &str = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(key: isize, sub: *const u16, opcoes: u32, acesso: u32, aberta: *mut isize) -> i32;
    fn RegEnumValueW(key: isize, i: u32, nome: *mut u16, tam_nome: *mut u32, res: *mut u32, tipo: *mut u32, dados: *mut c_void, tam: *mut u32) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}

#[derive(Debug, PartialEq)]
struct Fw {
    id: String,
    exe: String,
    dir: &'static str,
    ligada: bool,
    bloqueia: bool,
    remotos: Vec<String>, // vazio = qualquer endereço
}

// "%ProgramFiles%\x.exe" -> caminho de verdade
fn expandir(s: &str) -> String {
    s.split('%').enumerate().map(|(i, p)| if i % 2 == 1 { std::env::var(p).unwrap_or_else(|_| format!("%{p}%")) } else { p.to_string() }).collect()
}

// "v2.33|Action=Block|Active=TRUE|Dir=Out|App=C:\x.exe|RA4=10.0.0.1|EmbedCtxt=Elefante|". None = não é do Elefante.
fn ler_regra(id: &str, texto: &str) -> Option<Fw> {
    let campos: Vec<(&str, &str)> = texto.split('|').filter_map(|c| c.split_once('=')).collect();
    let campo = |k: &str| campos.iter().find(|(n, _)| *n == k).map_or("", |(_, v)| *v);
    (id.starts_with("Elefante-") && campo("EmbedCtxt") == GRUPO).then(|| Fw {
        id: id.to_string(),
        exe: expandir(campo("App")),
        dir: if campo("Dir") == "In" { "in" } else { "out" },
        ligada: campo("Active").eq_ignore_ascii_case("TRUE"),
        bloqueia: campo("Action") == "Block",
        remotos: campos.iter().filter(|(n, _)| n.starts_with("RA4") || n.starts_with("RA6")).map(|(_, v)| v.to_string()).collect(),
    })
}

fn ler_todas() -> Result<Vec<Fw>, String> {
    let sub: Vec<u16> = REGRAS.encode_utf16().chain([0]).collect();
    let mut key = 0isize;
    let r = unsafe { RegOpenKeyExW(HKLM, sub.as_ptr(), 0, 1, &mut key) }; // 1 = KEY_QUERY_VALUE
    if r != 0 {
        return Err(format!("A lista do Firewall do Windows ficou sem abrir (código {r}). Reabra o Elefante e tente de novo."));
    }
    let (mut nome, mut dados) = (vec![0u16; 16384], vec![0u16; 32768]);
    let mut v = Vec::new();
    for i in 0.. {
        let (mut tn, mut td, mut tipo) = (nome.len() as u32, (dados.len() * 2) as u32, 0u32);
        match unsafe { RegEnumValueW(key, i, nome.as_mut_ptr(), &mut tn, std::ptr::null_mut(), &mut tipo, dados.as_mut_ptr().cast(), &mut td) } {
            0 => {
                let texto = String::from_utf16_lossy(&dados[..td as usize / 2]);
                v.extend(ler_regra(&String::from_utf16_lossy(&nome[..tn as usize]), texto.trim_end_matches('\0')));
            }
            234 => {} // maior que o espaço reservado: nenhuma regra do Elefante chega perto
            _ => break,
        }
    }
    unsafe { RegCloseKey(key) };
    Ok(v)
}

// Só as regras fixas; as da simulação aparecem no aviso do topo.
fn listar(c: &Cfg) -> Result<Vec<Regra>, String> {
    let mut v: Vec<Regra> = ler_todas()?
        .into_iter()
        .filter(|f| !f.id.starts_with(SIMULACAO))
        .map(|f| {
            let alcance = if f.remotos.is_empty() { "tudo" } else if f.remotos.iter().any(|r| r == INTERNET[0]) { "internet" } else { "endereco" };
            Regra {
                existe: Path::new(&f.exe).is_file(),
                alvo: identificar(c, &f.exe),
                dir: f.dir.into(),
                ligada: f.ligada,
                alterada: !f.bloqueia,
                alcance,
                endereco: if alcance == "endereco" { f.remotos.join(", ") } else { String::new() },
                id: f.id,
            }
        })
        .collect();
    v.sort_by_key(|r| (path_key(&r.alvo.exe), r.dir.clone()));
    Ok(v)
}

// O Firewall grava a mudança logo depois de o cmdlet voltar: espera um pouco antes de dizer que ela não aconteceu.
fn confirmar(limite: Duration, mut ok: impl FnMut() -> Result<bool, String>) -> Result<bool, String> {
    let inicio = Instant::now();
    loop {
        if ok()? {
            return Ok(true);
        }
        if inicio.elapsed() > limite {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(100));
    }
}
const CONFIRMA: Duration = Duration::from_secs(3);

// ---- alcance: para onde o bloqueio vale ----

// "api.exemplo.com", "https://api.exemplo.com/v1", "10.0.0.98" ou "10.0.0.0/24" -> os endereços que o Firewall entende.
// ponytail: o nome vira os IPs de agora; serviço que troca de IP (CDN) pode escapar numa simulação longa
fn resolver(texto: &str) -> Result<Vec<String>, String> {
    let mut v: Vec<String> = Vec::new();
    for item in texto.split([',', ';', ' ']).map(str::trim).filter(|s| !s.is_empty()) {
        let sem_esquema = item.split_once("://").map_or(item, |(_, r)| r);
        let rede = sem_esquema.split_once('/').and_then(|(ip, n)| {
            let ip = ip.parse::<IpAddr>().ok()?;
            // o Windows devolve a faixa com a máscara por extenso, e é ela que volta aqui na edição: 10.0.0.0/255.255.255.0
            let mascara = || n.parse::<Ipv4Addr>().ok().map(u32::from).filter(|m| ip.is_ipv4() && m.count_ones() == m.leading_ones()).map(|m| m.count_ones() as u8);
            let n = n.parse::<u8>().ok().or_else(mascara)?;
            (!item.contains("://") && n > 0 && n <= if ip.is_ipv4() { 32 } else { 128 }).then_some((ip, n))
        });
        let host = sem_esquema.split('/').next().unwrap_or_default();
        let ips: Vec<IpAddr> = if let Some((ip, _)) = rede {
            vec![ip]
        } else if let Ok(ip) = sem_esquema.parse::<IpAddr>() {
            vec![ip]
        } else {
            let host = host.split(':').next().unwrap_or_default();
            if host.is_empty() || !host.chars().all(|ch| ch.is_ascii_alphanumeric() || ".-".contains(ch)) {
                return Err(format!("Escreva o endereço como api.exemplo.com ou 10.0.0.98 (recebi \"{item}\")."));
            }
            (host, 443).to_socket_addrs().map_err(|_| format!("O endereço {host} ficou sem resposta do DNS. Confira o nome e se há internet agora."))?.map(|a| a.ip()).collect()
        };
        if ips.iter().any(|ip| ip.is_loopback() || ip.is_unspecified()) {
            return Err(format!("{item} é deste computador, e o Firewall do Windows não filtra a própria máquina. Escolha um endereço de fora."));
        }
        v.extend(ips.iter().map(|ip| rede.map_or(ip.to_string(), |(_, n)| format!("{ip}/{n}"))));
    }
    v.sort();
    v.dedup();
    if v.is_empty() { Err("Escreva o endereço que será bloqueado (ex.: api.exemplo.com ou 10.0.0.98).".into()) } else { Ok(v) }
}

fn remotos(alcance: &str, endereco: &str) -> Result<Vec<String>, String> {
    match alcance {
        "tudo" => Ok(vec!["Any".into()]),
        "internet" => Ok(INTERNET.map(String::from).to_vec()),
        "endereco" => resolver(endereco),
        _ => Err("Escolha o que bloquear: tudo, só a internet ou um endereço.".into()),
    }
}

fn ps_lista(v: &[String]) -> String {
    v.iter().map(|s| ps_str(s)).collect::<Vec<_>>().join(",")
}

// Um id só serve se a regra está no grupo do Elefante: id de regra externa nunca chega aos cmdlets.
fn regra(c: &Cfg, id: &str) -> Result<Regra, String> {
    listar(c)?.into_iter().find(|r| r.id == id).ok_or_else(|| "Regra não encontrada no Firewall (foi apagada por fora?). Atualize a lista.".into())
}

fn duplicada(todas: &[Regra], exe: &str, dir: &str, alcance: &str, fora: &str) -> bool {
    // dois endereços no mesmo programa são duas regras diferentes
    todas.iter().any(|r| r.id != fora && r.dir == dir && r.alcance == alcance && alcance != "endereco" && path_key(&r.alvo.exe) == path_key(exe))
}

fn novo_id() -> String {
    format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0))
}

fn criar(c: &Cfg, exe: &str, dirs: &[String], alcance: &str, endereco: &str) -> Result<String, String> {
    let _t = TRAVA.lock().unwrap_or_else(|e| e.into_inner());
    let exe = validar_exe(exe)?;
    if dirs.is_empty() {
        return Err("Escolha a direção do bloqueio.".into());
    }
    let para = remotos(alcance, endereco)?;
    let ja = listar(c)?;
    let mut novas: Vec<&str> = Vec::new();
    for d in dirs {
        direcao(d)?;
        if !novas.contains(&d.as_str()) && !duplicada(&ja, &exe, d, alcance, "") {
            novas.push(d);
        }
    }
    if novas.is_empty() {
        return Err("Esse executável já tem bloqueio nessa direção (veja a lista).".into());
    }
    let alvo = identificar(c, &exe);
    let base = format!("Elefante-{}", novo_id());
    let mut script = Vec::new();
    for (i, d) in novas.iter().enumerate() {
        script.push(format!(
            "New-NetFirewallRule -Name {} -DisplayName {} -Group {} -Description {} -Program {} -Direction {} -RemoteAddress {} -Action Block -Profile Any -Enabled True | Out-Null",
            ps_str(&format!("{base}-{i}")),
            ps_str(&format!("Elefante: {} — {}", quem(&alvo), sentido(d))),
            ps_str(GRUPO),
            ps_str("Criada pelo Elefante: bloqueia a rede só deste executável."),
            ps_str(&exe),
            direcao(d)?,
            ps_lista(&para)
        ));
    }
    ps_admin(&script.join("\n"))?;
    // confere no Firewall antes de dizer que deu certo
    let feito = confirmar(CONFIRMA, || {
        let agora = listar(c)?;
        Ok(novas.iter().enumerate().all(|(i, d)| agora.iter().any(|r| r.id == format!("{base}-{i}") && r.ligada && r.dir == *d && path_key(&r.alvo.exe) == path_key(&exe))))
    })?;
    if !feito {
        return Err("O Firewall não confirmou o bloqueio; confira a lista.".into());
    }
    let feitas: Vec<&str> = novas.iter().map(|d| sentido(d)).collect();
    Ok(format!("{} bloqueado ({}).", quem(&alvo), feitas.join(" e ")))
}

fn ligar(c: &Cfg, id: &str, on: bool) -> Result<String, String> {
    let _t = TRAVA.lock().unwrap_or_else(|e| e.into_inner());
    let r = regra(c, id)?;
    if on && !r.existe {
        return Err(format!(
            "O executável não existe mais em {}.\nA regra continua presa a esse caminho: nada foi passado para outra versão. Edite ou remova a regra.",
            r.alvo.exe
        ));
    }
    ps_admin(&format!("{}-NetFirewallRule -Name {}", if on { "Enable" } else { "Disable" }, ps_str(id)))?;
    if !confirmar(CONFIRMA, || Ok(regra(c, id)?.ligada == on))? {
        return Err("O Firewall não confirmou a mudança; confira a lista.".into());
    }
    Ok(format!("Bloqueio de {} de {} {}.", sentido(&r.dir), quem(&r.alvo), if on { "ativado" } else { "desativado" }))
}

fn editar(c: &Cfg, id: &str, exe: &str, dir: &str, alcance: &str, endereco: &str) -> Result<String, String> {
    let _t = TRAVA.lock().unwrap_or_else(|e| e.into_inner());
    let todas = listar(c)?;
    if !todas.iter().any(|r| r.id == id) {
        return Err("Regra não encontrada no Firewall (foi apagada por fora?). Atualize a lista.".into());
    }
    let exe = validar_exe(exe)?;
    let d = direcao(dir)?;
    let para = remotos(alcance, endereco)?;
    if duplicada(&todas, &exe, dir, alcance, id) {
        return Err("Já existe outra regra com esse executável e direção.".into());
    }
    let alvo = identificar(c, &exe);
    ps_admin(&format!(
        "Set-NetFirewallRule -Name {} -Program {} -Direction {d} -RemoteAddress {} -NewDisplayName {}",
        ps_str(id),
        ps_str(&exe),
        ps_lista(&para),
        ps_str(&format!("Elefante: {} — {}", quem(&alvo), sentido(dir)))
    ))?;
    let feito = confirmar(CONFIRMA, || {
        let r = regra(c, id)?;
        Ok(r.dir == dir && r.alcance == alcance && path_key(&r.alvo.exe) == path_key(&exe))
    })?;
    if !feito {
        return Err("O Firewall não confirmou a alteração; confira a lista.".into());
    }
    Ok(format!("Regra alterada: {} — {}.", quem(&alvo), sentido(dir)))
}

fn remover(c: &Cfg, id: &str) -> Result<String, String> {
    let _t = TRAVA.lock().unwrap_or_else(|e| e.into_inner());
    let r = regra(c, id)?;
    ps_admin(&format!("Remove-NetFirewallRule -Name {}", ps_str(id)))?;
    if !confirmar(CONFIRMA, || Ok(!listar(c)?.iter().any(|x| x.id == id)))? {
        return Err("O Firewall não confirmou a remoção; confira a lista.".into());
    }
    Ok(format!("Bloqueio de {} de {} removido.", sentido(&r.dir), quem(&r.alvo)))
}

// ---- simulação: sem internet por um tempo ----

#[derive(Serialize)]
pub struct Alvo {
    id: &'static str,
    nome: &'static str,
    exes: Vec<String>, // o que será bloqueado
    no_apache: bool,   // o PHP roda dentro do httpd.exe: todos os sites do Apache entram juntos
}

// Todas as versões instaladas, e não só as em uso: trocar de versão no meio da simulação não devolve a internet.
// A bin sai da config salva e da config com que o servidor web subiu (podem ser outras).
// ponytail: uma versão baixada durante a simulação fica de fora dela; para incluir, a troca teria que pedir administrador
fn alvos(salva: &Cfg, no_ar: &[Cfg]) -> Vec<Alvo> {
    let (mut php, mut no_apache) = (Vec::new(), false);
    for c in std::iter::once(salva).chain(no_ar) {
        let b = Path::new(&c.bin);
        no_apache |= !apache::usa_fastcgi(c);
        let phps = menu::versions(&b.join("php"));
        for a in menu::versions(&b.join("apache")) {
            // o Apache só entra se algum PHP rodar dentro dele, como módulo
            if phps.iter().any(|p| !apache::usa_fastcgi(&Cfg { php: p.clone(), apache: a.clone(), ..c.clone() })) {
                php.push(b.join("apache").join(&a).join("bin/httpd.exe"));
            }
        }
        for v in phps {
            php.extend(["php.exe", "php-cgi.exe"].map(|x| b.join("php").join(&v).join(x)));
        }
    }
    let todas = |qual: &str, pasta: &str, exe: &str| versoes_de(salva, qual).iter().map(|v| Path::new(&salva.bin).join(pasta).join(v).join(exe)).collect::<Vec<_>>();
    let exes = |v: Vec<PathBuf>| {
        let mut v: Vec<String> = v.into_iter().filter(|p| p.is_file()).map(|p| win_path(&p)).collect();
        v.sort();
        v.dedup();
        v
    };
    [
        Alvo { id: "php", nome: "PHP e sites", exes: exes(php), no_apache },
        Alvo { id: "node", nome: "Node.js", exes: exes(todas("node", "nodejs", "node.exe")), no_apache: false },
        Alvo { id: "python", nome: "Python", exes: exes(todas("python", "python", "python.exe")), no_apache: false },
    ]
    .into_iter()
    .filter(|a| !a.exes.is_empty())
    .collect()
}

fn alvos_do_app(st: &App) -> Vec<Alvo> {
    let no_ar: Vec<Cfg> = ["apache", "nginx"].iter().filter_map(|s| no_ar(st, s)).collect();
    alvos(&load_cfg(&st.home), &no_ar)
}

// Enquanto este arquivo existir, a simulação continua: apagá-lo é a ordem de liberar, que não precisa de admin.
fn sinal(home: &Path) -> PathBuf {
    home.join("firewall-simulacao.json")
}

#[derive(Serialize, Deserialize, Default)]
struct Sinal {
    dono: u32,
    fim: u64, // segundos desde 1970; 0 = até liberar
    texto: String,
}

fn unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// O que o PowerShell elevado faz: cria, espera e desfaz. O `finally` desfaz também quando a criação para no meio.
// Elefante fechado (ou morto) libera a rede; se o PC desligar antes, as regras sobram e o aviso do topo as mostra.
fn roteiro(base: &str, exes: &[String], para: &[String], minutos: u32, sinal: &Path, erro: &Path, dono: u32) -> String {
    format!(
        "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'\n\
         $nomes=@(); $i=0\n\
         try {{\n\
         Get-NetFirewallRule -Group {grupo} -ErrorAction SilentlyContinue | Where-Object {{ $_.Name -like '{SIMULACAO}*' }} | Remove-NetFirewallRule\n\
         foreach ($e in @({exes})) {{ $n='{base}-'+$i; $i++; $nomes+=$n\n\
         New-NetFirewallRule -Name $n -DisplayName ('Elefante: simulação sem internet ('+[IO.Path]::GetFileName($e)+')') -Group {grupo} -Description 'Temporária: o Elefante apaga sozinho.' -Program $e -Direction Outbound -RemoteAddress @({para}) -Action Block -Profile Any -Enabled True | Out-Null }}\n\
         $r=[Diagnostics.Stopwatch]::StartNew()\n\
         while ((Test-Path -LiteralPath {sinal}) -and (Get-Process -Id {dono} -ErrorAction SilentlyContinue) -and ({segundos} -eq 0 -or $r.Elapsed.TotalSeconds -lt {segundos})) {{ Start-Sleep -Milliseconds 500 }}\n\
         }} catch {{ [IO.File]::WriteAllText({erro}, $_.Exception.Message) }}\n\
         finally {{ foreach ($n in $nomes) {{ Remove-NetFirewallRule -Name $n -ErrorAction SilentlyContinue }} }}",
        grupo = ps_str(GRUPO),
        exes = ps_lista(exes),
        para = ps_lista(para),
        sinal = ps_str(&sinal.to_string_lossy()),
        erro = ps_str(&erro.to_string_lossy()),
        segundos = minutos * 60,
    )
}

fn regras_da_simulacao() -> Result<Vec<Fw>, String> {
    Ok(ler_todas()?.into_iter().filter(|r| r.id.starts_with(SIMULACAO)).collect())
}

fn simular(home: &Path, exes: &[String], quem: &str, alcance: &str, endereco: &str, minutos: u32) -> Result<String, String> {
    let _t = TRAVA.lock().unwrap_or_else(|e| e.into_inner());
    if !regras_da_simulacao()?.is_empty() {
        return Err("Já existe uma simulação ligada. Use Liberar agora, no aviso do topo, e ligue a nova.".into());
    }
    if exes.is_empty() {
        return Err("Marque o que fica sem internet: PHP e sites, Node.js ou Python.".into());
    }
    if minutos > 24 * 60 {
        return Err("O tempo vai até 24 horas. Para bloquear sem prazo, escolha Até eu liberar.".into());
    }
    let para = remotos(alcance, endereco)?;
    let texto = match alcance {
        "tudo" => format!("{quem} sem nenhuma rede"),
        "internet" => format!("{quem} sem internet (a rede local continua)"),
        _ => format!("{quem} sem acesso a {}", endereco.trim()),
    };
    let (arq, erro) = (sinal(home), home.join("firewall-simulacao.erro"));
    let dono = std::process::id();
    let _ = fs::remove_file(&erro);
    let gravar = |fim| gravar_atomico(&arq, &serde_json::to_string(&Sinal { dono, fim, texto: texto.clone() }).unwrap()).map_err(|e| e.to_string());
    gravar(0)?;
    let base = format!("{SIMULACAO}{}", novo_id());
    // sem -Wait: ele fica aberto até a hora de liberar
    let r = ps(&format!(
        "Start-Process powershell -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-EncodedCommand','{}'",
        encoded(&roteiro(&base, exes, &para, minutos, &arq, &erro, dono))
    ));
    if r.is_err() {
        let _ = fs::remove_file(&arq);
        return Err("A simulação ficou desligada: ela precisa da permissão de administrador que o Windows pediu.".into());
    }
    let pronto = confirmar(Duration::from_secs(30), || Ok(erro.exists() || regras_da_simulacao()?.iter().filter(|r| r.ligada).count() >= exes.len()));
    let motivo = fs::read_to_string(&erro).ok();
    let _ = fs::remove_file(&erro);
    if motivo.is_some() || !matches!(pronto, Ok(true)) {
        let _ = fs::remove_file(&arq); // o elevado desfaz o que tiver criado
        return Err(format!("A simulação ficou desligada: o Firewall do Windows não aceitou o bloqueio. {}", motivo.unwrap_or_default().trim()));
    }
    gravar(if minutos == 0 { 0 } else { unix() + minutos as u64 * 60 })?;
    Ok(format!("{texto}. {}", if minutos == 0 { "Vale até você liberar ou fechar o Elefante.".to_string() } else { format!("Volta sozinho em {minutos} min.") }))
}

fn liberar(home: &Path) -> Result<String, String> {
    let _t = TRAVA.lock().unwrap_or_else(|e| e.into_inner());
    let _ = fs::remove_file(sinal(home));
    if !confirmar(Duration::from_secs(6), || Ok(regras_da_simulacao()?.is_empty()))? {
        // ninguém esperando a ordem (o PC desligou no meio da simulação): apaga por aqui
        ps_admin(&format!("Get-NetFirewallRule -Group {} | Where-Object {{ $_.Name -like '{SIMULACAO}*' }} | Remove-NetFirewallRule", ps_str(GRUPO)))?;
        if !confirmar(CONFIRMA, || Ok(regras_da_simulacao()?.is_empty()))? {
            return Err("O bloqueio continua ligado no Firewall do Windows. Tente liberar de novo.".into());
        }
    }
    Ok("Rede liberada.".into())
}

#[derive(Serialize)]
pub struct Bloqueio {
    simulacao: bool,
    texto: String,
    fim: u64,
    sobrou: bool, // simulação sem o Elefante que a ligou: não vai se desfazer sozinha
    fixas: usize, // regras fixas ligadas
}

// O que está bloqueado agora, para o aviso do topo. None = nada.
pub fn bloqueio(home: &Path) -> Option<Bloqueio> {
    let todas = ler_todas().ok()?;
    let ligadas = |sim: bool| todas.iter().filter(|r| r.ligada && r.bloqueia && r.id.starts_with(SIMULACAO) == sim).count();
    let (simulacao, fixas) = (ligadas(true) > 0, ligadas(false));
    if !simulacao {
        // acabou o prazo: o sinal que sobrou sai. Com a trava ocupada, uma simulação está subindo e precisa dele.
        if let Ok(_t) = TRAVA.try_lock() {
            let _ = fs::remove_file(sinal(home));
        }
        return (fixas > 0).then(|| Bloqueio { simulacao, texto: String::new(), fim: 0, sobrou: false, fixas });
    }
    let s: Sinal = fs::read_to_string(sinal(home)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    Some(Bloqueio { simulacao, sobrou: s.dono != std::process::id(), texto: s.texto, fim: s.fim, fixas })
}

#[tauri::command(async)]
pub fn fw_alvos(st: State<App>) -> Vec<Alvo> {
    alvos_do_app(&st)
}

#[tauri::command(async)]
pub fn fw_simular(st: State<App>, quais: Vec<String>, alcance: String, endereco: String, minutos: u32) -> Result<String, String> {
    let a: Vec<Alvo> = alvos_do_app(&st).into_iter().filter(|a| quais.iter().any(|q| q == a.id)).collect();
    let nomes = a.iter().map(|a| a.nome).collect::<Vec<_>>().join(", ");
    let exes: Vec<String> = a.into_iter().flat_map(|a| a.exes).collect();
    let r = simular(&st.home, &exes, &nomes, &alcance, &endereco, minutos);
    if r.is_ok() {
        extras::registrar(&st.home, &format!("simulação de rede ligada: {nomes}, {alcance}, {minutos} min"));
    }
    r
}

#[tauri::command(async)]
pub fn fw_liberar(st: State<App>) -> Result<String, String> {
    liberar(&st.home)
}

#[tauri::command(async)]
pub fn fw_exes(st: State<App>) -> Vec<Exe> {
    descobrir(&load_cfg(&st.home))
}

#[tauri::command(async)]
pub fn fw_listar(st: State<App>) -> Result<Vec<Regra>, String> {
    listar(&load_cfg(&st.home))
}

// dirs: ["in"], ["out"] ou ["in", "out"] (Ambas = duas regras independentes)
#[tauri::command(async)]
pub fn fw_criar(st: State<App>, exe: String, dirs: Vec<String>, alcance: String, endereco: String) -> Result<String, String> {
    criar(&load_cfg(&st.home), &exe, &dirs, &alcance, &endereco)
}

#[tauri::command(async)]
pub fn fw_ligar(st: State<App>, id: String, on: bool) -> Result<String, String> {
    ligar(&load_cfg(&st.home), &id, on)
}

#[tauri::command(async)]
pub fn fw_editar(st: State<App>, id: String, exe: String, dir: String, alcance: String, endereco: String) -> Result<String, String> {
    editar(&load_cfg(&st.home), &id, &exe, &dir, &alcance, &endereco)
}

#[tauri::command(async)]
pub fn fw_remover(st: State<App>, id: String) -> Result<String, String> {
    remover(&load_cfg(&st.home), &id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin_teste(nome: &str) -> PathBuf {
        let b = std::env::temp_dir().join(format!("elefante-teste-fw-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&b);
        b
    }

    fn exe(p: PathBuf) -> PathBuf {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "x").unwrap();
        p
    }

    #[test]
    fn cada_versao_e_um_executavel_proprio() {
        let b = bin_teste("descobrir");
        let php85 = exe(b.join("php/php-8.5.0/php.exe"));
        exe(b.join("php/php-8.4.27/php.exe"));
        exe(b.join("php/php-8.4.27/php-cgi.exe"));
        exe(b.join("apache/httpd-2.4.62/bin/httpd.exe"));
        fs::create_dir_all(b.join("apache/httpd-2.4.58")).unwrap(); // pasta sem httpd.exe: não entra
        let mut c = Cfg { bin: fwd(&b), php: "php-8.5.0".into(), apache: "httpd-2.4.62".into(), ..Cfg::default() };

        let l = descobrir(&c);
        let ver = |v: &str| l.iter().filter(|x| x.versao == v).map(|x| (x.ativa, Path::new(&x.exe).file_name().unwrap().to_string_lossy().to_string())).collect::<Vec<_>>();
        assert_eq!(ver("php-8.5.0"), vec![(Some(true), "php.exe".to_string())]);
        assert_eq!(ver("php-8.4.27"), vec![(Some(false), "php.exe".to_string()), (Some(false), "php-cgi.exe".to_string())]);
        assert_eq!(ver("httpd-2.4.62"), vec![(Some(true), "httpd.exe".to_string())]);
        assert!(ver("httpd-2.4.58").is_empty());
        assert!(l.iter().all(|x| Path::new(&x.exe).is_absolute() && !x.exe.contains('/')));

        // caminho com outra caixa e "/" ainda é o mesmo PHP 8.5
        let e = identificar(&c, &php85.to_string_lossy().to_uppercase().replace('\\', "/"));
        assert_eq!((e.ferramenta.as_str(), e.versao.to_lowercase().as_str(), e.ativa), ("PHP", "php-8.5.0", Some(true)));
        // trocar a versão ativa não muda a qual versão o caminho pertence: só deixa de ser a ativa
        c.php = "php-8.4.27".into();
        let e = identificar(&c, &php85.to_string_lossy());
        assert_eq!((e.versao.as_str(), e.ativa), ("php-8.5.0", Some(false)));
        // versão apagada continua identificada (para avisar "não encontrado" sem trocar de versão)
        let e = identificar(&c, &win_path(&b.join("php/php-8.3.30/php.exe")));
        assert_eq!((e.ferramenta.as_str(), e.versao.as_str(), e.ativa), ("PHP", "php-8.3.30", Some(false)));
        assert_eq!(identificar(&c, r"D:\outro\app.exe").ativa, None, "fora do bin = personalizado");
        assert_eq!(identificar(&c, &win_path(&b.join("php/php-8.5.0/ext/x.exe"))).ativa, None);
        let _ = fs::remove_dir_all(&b);
    }

    #[test]
    fn so_aceita_exe_absoluto_que_existe() {
        let b = bin_teste("validar");
        let ok = exe(b.join("app.exe"));
        assert_eq!(validar_exe(&format!("  {}  ", ok.display())).unwrap(), win_path(&ok));
        assert!(validar_exe("app.exe").is_err(), "relativo");
        assert!(validar_exe(&b.join("faltando.exe").to_string_lossy()).is_err());
        assert!(validar_exe(&b.join("x.bat").to_string_lossy()).is_err());
        assert!(validar_exe(&format!("{}\\..\\app.exe", b.join("sub").display())).is_err(), "sem ..");
        assert!(validar_exe("C:\\a\tb\\app.exe").is_err(), "caractere de controle");
        assert!(direcao("both").is_err() && direcao("out").is_ok());
        let _ = fs::remove_dir_all(&b);
    }

    // O texto volta do PowerShell idêntico: aspas, $(), ; e crase não viram comando.
    #[test]
    fn aspas_nao_escapam_no_powershell() {
        for s in [r"C:\O'Brien\php.exe", "'; Remove-Item C:\\nada -WhatIf; '", "C:\\o’neil\\‘x’‚‛.exe", "$(calc) `n $env:PATH", "Usuário\\ação"] {
            assert_eq!(ps(&format!("[Console]::Out.Write({})", ps_str(s))).unwrap(), s);
        }
    }

    #[test]
    fn regra_do_registro_vira_regra() {
        let r = ler_regra("Elefante-1a-0", r"v2.33|Action=Block|Active=TRUE|Dir=Out|App=C:\php\php.exe|RA4=10.0.0.98|RA4=10.0.0.99|Name=Elefante: PHP — saída|EmbedCtxt=Elefante|").unwrap();
        assert_eq!(r, Fw { id: "Elefante-1a-0".into(), exe: r"C:\php\php.exe".into(), dir: "out", ligada: true, bloqueia: true, remotos: vec!["10.0.0.98".into(), "10.0.0.99".into()] });
        let r = ler_regra("Elefante-1a-1", r"v2.33|Action=Allow|Active=FALSE|Dir=In|App=%SystemRoot%\x.exe|EmbedCtxt=Elefante|").unwrap();
        assert!(!r.ligada && !r.bloqueia && r.dir == "in" && r.remotos.is_empty() && !r.exe.contains('%'), "{r:?}");
        assert!(ler_regra("Elefante-1a-2", "v2.33|Action=Block|Active=TRUE|Dir=Out|App=x|EmbedCtxt=Outro|").is_none(), "grupo de outro programa");
        assert!(ler_regra("{ABC}", "v2.33|Action=Block|Active=TRUE|Dir=Out|App=x|EmbedCtxt=Elefante|").is_none(), "id de fora");
    }

    #[test]
    fn endereco_vira_o_que_o_firewall_entende() {
        assert_eq!(resolver("10.0.0.98, 10.0.0.0/24; 10.0.0.98").unwrap(), ["10.0.0.0/24", "10.0.0.98"]);
        assert_eq!(resolver("http://10.0.0.98/rota").unwrap(), ["10.0.0.98"]);
        assert_eq!(resolver("10.0.0.0/255.255.255.0, 10.0.0.98/255.255.255.255").unwrap(), ["10.0.0.0/24", "10.0.0.98/32"], "como o Windows devolve a faixa");
        for ruim in ["", " , ", "127.0.0.1", "localhost", "::1", "0.0.0.0", "a'b", "$(calc)", "https://"] {
            assert!(resolver(ruim).is_err(), "{ruim}");
        }
        assert!(remotos("qualquer", "").is_err());
        // a rede local fica de fora do alcance "internet"
        let n = |s: &str| u32::from(s.parse::<std::net::Ipv4Addr>().unwrap());
        let bloqueado = |ip: &str| INTERNET.iter().filter_map(|f| f.split_once('-')).any(|(a, b)| (n(a)..=n(b)).contains(&n(ip)));
        for local in ["10.0.0.98", "127.0.0.1", "169.254.1.1", "172.16.0.1", "172.31.255.255", "192.168.0.10", "100.64.0.1", "224.0.0.251"] {
            assert!(!bloqueado(local), "{local}");
        }
        for fora in ["1.1.1.1", "8.8.8.8", "9.9.9.9", "11.0.0.1", "100.63.0.1", "100.128.0.1", "172.15.0.1", "172.32.0.1", "192.167.0.1", "192.169.0.1", "200.1.1.1"] {
            assert!(bloqueado(fora), "{fora}");
        }
    }

    // O PHP como módulo roda no httpd.exe; NTS, no php-cgi.exe. Entram todas as versões instaladas: trocar no meio da
    // simulação não devolve a internet.
    #[test]
    fn simulacao_bloqueia_quem_roda_o_php() {
        let b = bin_teste("alvos");
        exe(b.join("apache/ap/bin/httpd.exe"));
        exe(b.join("php/ts/php8apache2_4.dll"));
        exe(b.join("apache/sem-php/bin/httpd.exe"));
        exe(b.join("apache/sem-php/bin/libhttpd.dll"));
        fs::write(b.join("apache/sem-php/bin/libhttpd.dll"), "MSVCR110.dll").unwrap(); // de outra família: nenhum PHP daqui roda dentro dele
        for p in ["ts", "nts"] {
            exe(b.join(format!("php/{p}/php.exe")));
            exe(b.join(format!("php/{p}/php-cgi.exe")));
        }
        exe(b.join("nodejs/n1/node.exe"));
        exe(b.join("nodejs/n2/node.exe"));
        let c = Cfg { bin: fwd(&b), www: fwd(&b.join("www")), apache: "ap".into(), php: "ts".into(), ..Cfg::default() };
        let nomes = |a: &Alvo| a.exes.iter().map(|e| e.rsplit('\\').take(2).collect::<Vec<_>>().join("<")).collect::<Vec<_>>();
        let todos = ["httpd.exe<bin", "php-cgi.exe<nts", "php.exe<nts", "php-cgi.exe<ts", "php.exe<ts"];

        let v = alvos(&c, &[]);
        assert_eq!(v.iter().map(|a| a.id).collect::<Vec<_>>(), ["php", "node"], "sem Python instalado, ele nem aparece");
        assert_eq!((nomes(&v[0]), v[0].no_apache), (todos.map(String::from).to_vec(), true));
        assert_eq!(nomes(&v[1]), ["node.exe<n1", "node.exe<n2"]);

        // em uso, a NTS: a TS entra junto, com o Apache que passaria a rodá-la
        let nts = Cfg { php: "nts".into(), ..c.clone() };
        let v = alvos(&nts, &[]);
        assert_eq!((nomes(&v[0]), v[0].no_apache), (todos.map(String::from).to_vec(), false));
        // PHP trocado com o Apache no ar: o que está rodando ainda é o de dentro dele
        assert!(alvos(&nts, &[c])[0].no_apache);
        let _ = fs::remove_dir_all(&b);
    }

    // O roteiro elevado com cmdlets de mentira, que anotam num arquivo: cria, espera e desfaz nos três casos.
    #[test]
    fn simulacao_se_desfaz_com_a_ordem_o_prazo_ou_o_elefante_fechado() {
        let d = bin_teste("roteiro");
        let rodar = |nome: &'static str, minutos: u32, dono: u32, falha: bool| {
            let p = d.join(nome);
            fs::create_dir_all(&p).unwrap();
            let (s, e, anot) = (p.join("sinal"), p.join("erro"), p.join("anotado.txt"));
            fs::write(&s, "x").unwrap();
            let a = ps_str(&anot.to_string_lossy());
            let falso = format!(
                "function Get-NetFirewallRule {{ }}\n\
                 function New-NetFirewallRule {{ param($Name,$DisplayName,$Group,$Description,$Program,$Direction,$RemoteAddress,$Action,$Profile,$Enabled) if ({} -and $Program -like '*b.exe') {{ throw 'recusado' }}; Add-Content -LiteralPath {a} \"criou $Name $Program $($RemoteAddress.Count)\" }}\n\
                 function Remove-NetFirewallRule {{ param([Parameter(ValueFromPipeline)]$x,$Name) process {{ if ($Name) {{ Add-Content -LiteralPath {a} \"apagou $Name\" }} }} }}\n",
                if falha { "$true" } else { "$false" }
            );
            let r = roteiro("Elefante-sim-t", &[r"C:\a's\a.exe".into(), r"C:\b.exe".into()], &remotos("internet", "").unwrap(), minutos, &s, &e, dono);
            // o prazo em minutos viraria um teste de 1 min: aqui, 1 min = 1 s
            let t = thread::spawn(move || ps(&(falso + &r.replace("60 -eq 0", "1 -eq 0").replace("-lt 60", "-lt 1"))));
            (t, s, e, anot)
        };
        let eu = std::process::id();
        let (ordem, prazo, morto, recusa) = (rodar("ordem", 0, eu, false), rodar("prazo", 1, eu, false), rodar("morto", 0, i32::MAX as u32, false), rodar("recusa", 0, eu, true));
        let ler = |f: &Path| fs::read_to_string(f).unwrap_or_default();
        let inicio = Instant::now();
        // pelo tamanho: ler o arquivo no meio da escrita faria o Add-Content falhar
        while fs::metadata(&ordem.3).map_or(0, |m| m.len()) < 74 {
            assert!(!ordem.2.exists() && inicio.elapsed() < Duration::from_secs(60), "as regras não foram criadas: {}", ler(&ordem.2));
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_millis(1200));
        assert!(!ler(&ordem.3).contains("apagou"), "sem ordem, continua bloqueado");
        fs::remove_file(&ordem.1).unwrap();
        let esperado = "criou Elefante-sim-t-0 C:\\a's\\a.exe 8|criou Elefante-sim-t-1 C:\\b.exe 8|apagou Elefante-sim-t-0|apagou Elefante-sim-t-1";
        for (nome, (t, _, erro, anot)) in [("ordem", ordem), ("prazo", prazo), ("morto", morto)] {
            t.join().unwrap().unwrap();
            assert_eq!(ler(&anot).lines().collect::<Vec<_>>().join("|"), esperado, "{nome}");
            assert!(!erro.exists(), "{nome}");
        }
        let (t, _, erro, anot) = recusa;
        t.join().unwrap().unwrap();
        assert!(ler(&erro).contains("recusado") && ler(&anot).contains("apagou Elefante-sim-t-0"), "falhou na 2ª: desfaz a 1ª e diz o motivo");
        let _ = fs::remove_dir_all(&d);
    }

    // Só lê (sem admin): o registro abre e a resposta é entendida, com ou sem regras.
    #[test]
    fn le_o_firewall_sem_admin() {
        listar(&Cfg::default()).unwrap();
    }

    // Firewall de verdade: precisa de terminal como administrador e internet. Dois "PHPs" (cópias do curl.exe
    // do Windows) em versões diferentes; bloquear a saída de um não pode afetar o outro.
    #[test]
    #[ignore = "mexe no Firewall: rode `cargo test -- --ignored` num terminal como administrador"]
    fn firewall_real_bloqueia_so_a_versao_escolhida() {
        let b = bin_teste("real");
        let (p85, p84) = (b.join("php/php-8.5.0/php.exe"), b.join("php/php-8.4.27/php.exe"));
        for p in [&p85, &p84] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::copy(r"C:\Windows\System32\curl.exe", p).unwrap();
        }
        let c = Cfg { bin: fwd(&b), php: "php-8.5.0".into(), ..Cfg::default() };
        let rede = |p: &PathBuf| Command::new(p).args(["-s", "-o", "NUL", "-m", "8", "http://1.1.1.1"]).status().unwrap().success();

        // limpa o que este teste criar, mesmo se uma verificação falhar
        struct Limpa(Cfg, String);
        impl Drop for Limpa {
            fn drop(&mut self) {
                for r in listar(&self.0).unwrap_or_default() {
                    if path_key(&r.alvo.exe).starts_with(&self.1) {
                        let _ = remover(&self.0, &r.id);
                    }
                }
            }
        }
        let _limpa = Limpa(c.clone(), path_key(&b.to_string_lossy()));

        assert!(rede(&p85) && rede(&p84), "sem internet não dá pra testar");
        criar(&c, &p85.to_string_lossy(), &["out".into()], "tudo", "").unwrap();
        assert!(criar(&c, &p85.to_string_lossy(), &["out".into()], "tudo", "").is_err(), "sem duplicar");
        thread::sleep(Duration::from_secs(1));
        assert!(!rede(&p85), "PHP 8.5 bloqueado");
        assert!(rede(&p84), "PHP 8.4 continua com rede");

        // trocar a versão ativa não move a regra
        let c84 = Cfg { php: "php-8.4.27".into(), ..c.clone() };
        let r = listar(&c84).unwrap().into_iter().find(|r| path_key(&r.alvo.exe) == path_key(&p85.to_string_lossy())).unwrap();
        assert_eq!((r.alvo.versao.as_str(), r.alvo.ativa, r.dir.as_str()), ("php-8.5.0", Some(false), "out"));
        assert!(!rede(&p85) && rede(&p84));

        ligar(&c, &r.id, false).unwrap();
        thread::sleep(Duration::from_secs(1));
        assert!(rede(&p85), "desativada");
        remover(&c, &r.id).unwrap();
        assert!(!listar(&c).unwrap().iter().any(|x| x.id == r.id));

        // só um endereço: o resto continua
        let abre = |p: &PathBuf, url: &str| Command::new(p).args(["-s", "-o", "NUL", "-m", "8", url]).status().unwrap().success();
        criar(&c, &p85.to_string_lossy(), &["out".into()], "endereco", "1.1.1.1").unwrap();
        thread::sleep(Duration::from_secs(1));
        assert!(!abre(&p85, "http://1.1.1.1") && abre(&p85, "http://1.0.0.1"), "só o 1.1.1.1");
        let r = listar(&c).unwrap().into_iter().find(|r| path_key(&r.alvo.exe) == path_key(&p85.to_string_lossy())).unwrap();
        assert_eq!((r.alcance, r.endereco.as_str()), ("endereco", "1.1.1.1"));
        editar(&c, &r.id, &p85.to_string_lossy(), "out", "internet", "").unwrap();
        thread::sleep(Duration::from_secs(1));
        assert!(!abre(&p85, "http://1.0.0.1"), "agora a internet toda");
        remover(&c, &r.id).unwrap();

        // simulação: liga, aparece no aviso do topo e libera sem outro pedido de administrador
        let home = b.join("dados");
        fs::create_dir_all(&home).unwrap();
        simular(&home, &[win_path(&p85)], "PHP e sites", "internet", "", 5).unwrap();
        thread::sleep(Duration::from_secs(1));
        assert!(!rede(&p85) && rede(&p84));
        let aviso = bloqueio(&home).unwrap();
        assert!(aviso.simulacao && !aviso.sobrou && aviso.fim > unix());
        assert!(!listar(&c).unwrap().iter().any(|x| path_key(&x.alvo.exe) == path_key(&p85.to_string_lossy())), "fora da lista de regras fixas");
        liberar(&home).unwrap();
        thread::sleep(Duration::from_secs(1));
        assert!(rede(&p85) && regras_da_simulacao().unwrap().is_empty());
        let _ = fs::remove_dir_all(&b);
    }
}
