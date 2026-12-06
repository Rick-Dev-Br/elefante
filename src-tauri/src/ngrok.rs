// Compartilhar um site pela internet com o ngrok (baixado em Componentes). Um site por vez: o processo fica no mapa
// dos serviços como "ngrok" e para junto com o Elefante. A conta (authtoken) se configura no terminal com
// `ngrok config add-authtoken`; o Elefante não lê.
use super::*;

static LINK: Mutex<Option<(String, String)>> = Mutex::new(None); // (site, link público)
const ESPERA_LINK: Duration = Duration::from_secs(20);
const SEM_CONTA: &str = "O ngrok pede uma conta grátis. Crie em dashboard.ngrok.com, copie o authtoken e rode no Terminal do Elefante: ngrok config add-authtoken <seu token>. Depois compartilhe de novo.";

// O link sai do log em JSON: {"msg":"started tunnel", ..., "url":"https://....ngrok-free.app"}
fn link_no_log(log: &str) -> Option<String> {
    log.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find_map(|v| v["url"].as_str().filter(|u| u.starts_with("https://")).map(String::from))
}

// (site, link) enquanto o ngrok estiver no ar.
pub fn link(st: &App) -> Option<(String, String)> {
    if running(st, "ngrok") { LINK.lock().unwrap().clone() } else { None }
}

#[tauri::command(async)]
pub fn compartilhar(st: State<App>, site: String) -> Result<String, String> {
    let c = load_cfg(&st.home);
    let exe = Path::new(&c.bin).join("ngrok").join("ngrok.exe");
    if !exe.is_file() {
        return Err("Para compartilhar, instale o ngrok em Ajustes → Componentes e tente de novo.".into());
    }
    if !nomes_dos_sites(&c).contains(&site) {
        return Err("Esse site saiu da lista. Atualize a tela e tente de novo.".into());
    }
    let porta = if running(&st, "apache") {
        c.http_port
    } else if running(&st, "nginx") {
        c.nginx_http_port
    } else {
        return Err("O link abre o site pelo Apache ou pelo Nginx. Ligue um deles no Painel e tente de novo.".into());
    };
    do_stop(&st, "ngrok");
    let logs = st.home.join("logs");
    fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    let log = logs.join("ngrok.log");
    // o Host do site faz o Apache ou o Nginx achar o vhost certo
    let mut cmd = Command::new(exe);
    cmd.args(["http", &format!("127.0.0.1:{porta}"), &format!("--host-header={site}.{}", c.domain), "--log", "stdout", "--log-format", "json"]);
    let mut ch = lancar(cmd, &log)?;
    let inicio = Instant::now();
    loop {
        let texto = fs::read_to_string(&log).unwrap_or_default();
        if let Some(url) = link_no_log(&texto) {
            *LINK.lock().unwrap() = Some((site.clone(), url.clone()));
            st.procs.lock().unwrap().insert("ngrok".into(), ch);
            extras::registrar(&st.home, &format!("ngrok: {site} compartilhado"));
            return Ok(url);
        }
        if ch.try_wait().ok().flatten().is_some() || inicio.elapsed() >= ESPERA_LINK {
            jobs::encerrar(&mut ch);
            if texto.contains("ERR_NGROK_4018") {
                return Err(SEM_CONTA.into());
            }
            return Err(format!("O link público ficou sem abrir agora. Confira a internet e tente de novo. Últimas linhas do ngrok:\n{}", tail(&log)));
        }
        thread::sleep(Duration::from_millis(200));
    }
}

#[tauri::command(async)]
pub fn compartilhar_parar(st: State<App>) -> String {
    do_stop(&st, "ngrok");
    *LINK.lock().unwrap() = None;
    "O link público foi desligado.".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_sai_da_linha_do_tunel_no_log_json() {
        let log = r#"{"lvl":"info","msg":"no configuration paths supplied"}
nada que seja json
{"lvl":"info","msg":"started tunnel","obj":"tunnels","name":"command_line","addr":"http://127.0.0.1:80","url":"https://abc-123.ngrok-free.app"}"#;
        assert_eq!(link_no_log(log).as_deref(), Some("https://abc-123.ngrok-free.app"));
        assert_eq!(link_no_log(r#"{"url":"http://sem-https"}"#), None);
    }
}
