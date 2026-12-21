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

// A porta e o Host que o servidor web no ar conhece: ele segue com o domínio e os sites de quando subiu. Com os salvos nos
// Ajustes, que são os da tela, o mesmo endereço pode ser de outro site, e o mesmo nome, de outra pasta.
fn destino(st: &App, site: &str) -> Result<(u16, String), String> {
    if sites_mudaram(st, &sites_signature(&load_cfg(&st.home))) {
        return Err("A lista de sites acabou de mudar, e o servidor ainda vai recarregar. Espere alguns segundos e compartilhe de novo.".into());
    }
    let (porta, c) = no_ar(st, "apache")
        .map(|c| (c.http_port, c))
        .or_else(|| no_ar(st, "nginx").map(|c| (c.nginx_http_port, c)))
        .ok_or("O link abre o site pelo Apache ou pelo Nginx. Ligue um deles no Painel e tente de novo.")?;
    if !nomes_dos_sites(&c).iter().any(|n| n == site) {
        return Err("Esse site saiu da lista. Atualize a tela e tente de novo.".into());
    }
    Ok((porta, format!("{site}.{}", c.domain)))
}

#[tauri::command(async)]
pub fn compartilhar(st: State<App>, site: String) -> Result<String, String> {
    let c = load_cfg(&st.home);
    let exe = Path::new(&c.bin).join("ngrok").join("ngrok.exe");
    if !exe.is_file() {
        return Err("Para compartilhar, instale o ngrok em Ajustes → Componentes e tente de novo.".into());
    }
    let (porta, host) = destino(&st, &site)?;
    do_stop(&st, "ngrok");
    let logs = st.home.join("logs");
    fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    let log = logs.join("ngrok.log");
    // o Host do site faz o Apache ou o Nginx achar o vhost certo
    let mut cmd = Command::new(exe);
    cmd.args(["http", &format!("127.0.0.1:{porta}"), &format!("--host-header={host}"), "--log", "stdout", "--log-format", "json"]);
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

    // O servidor no ar só conhece os sites de quando subiu: com outros nos Ajustes ou no disco, o link abriria o errado.
    #[test]
    fn compartilha_so_o_site_que_o_servidor_no_ar_conhece() {
        let h = std::env::temp_dir().join(format!("elefante-teste-ngrok-{}", std::process::id()));
        for s in ["www/loja", "www/loja.dev", "outra/loja"] {
            fs::create_dir_all(h.join(s)).unwrap();
        }
        let porta = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let c = Cfg { bin: fwd(&h.join("bin")), www: fwd(&h.join("www")), http_port: 8081, nginx_http_port: porta, ssl: false, proxies: [("app".to_string(), 5173)].into(), ..Cfg::default() };
        let st = App::new(h.clone());
        // "loja" + o domínio novo é o endereço do site loja.dev no servidor ligado
        let salva = Cfg { domain: "dev.lvh.me".into(), http_port: 80, ..c.clone() };
        save_cfg(&h, &salva).unwrap();
        assert!(destino(&st, "loja").unwrap_err().contains("Ligue um deles"));

        let subiu = |svc: &str, c: &Cfg| {
            let no_ar = Command::new("ping").args(["-n", "30", "127.0.0.1"]).creation_flags(NO_WINDOW).stdout(Stdio::null()).spawn().unwrap();
            st.subiu_com.lock().unwrap().insert(svc.into(), (c.clone(), sites_signature(c)));
            st.procs.lock().unwrap().insert(svc.into(), no_ar);
        };
        subiu("apache", &c);
        let r = (destino(&st, "loja"), destino(&st, "sumiu"), destino(&st, "app"));

        save_cfg(&h, &Cfg { www: fwd(&h.join("outra")), ..salva.clone() }).unwrap();
        let outra_pasta = destino(&st, "loja"); // a tela já mostra a loja da pasta nova
        save_cfg(&h, &salva).unwrap();
        fs::create_dir_all(h.join("www/app")).unwrap(); // pasta com o nome do proxy
        let pasta_nova = destino(&st, "app");
        let nginx = do_start(&st, "nginx"); // falha: não está instalado na bin do teste
        let nginx_falhou = destino(&st, "app");
        subiu("nginx", &salva); // já com a pasta nova; o Apache, que o link usa, segue com o proxy
        let nginx_subiu = destino(&st, "app");
        for mut p in std::mem::take(&mut *st.procs.lock().unwrap()).into_values() {
            jobs::encerrar(&mut p);
        }
        let _ = fs::remove_dir_all(&h);
        assert_eq!(r.0, Ok((8081, "loja.lvh.me".into())));
        assert!(r.1.unwrap_err().contains("saiu da lista"));
        assert_eq!(r.2, Ok((8081, "app.lvh.me".into())));
        assert!(nginx.is_err());
        let abriria_o_errado: Vec<_> = [("outra pasta", outra_pasta), ("pasta nova", pasta_nova), ("o Nginx falhou", nginx_falhou), ("o Nginx subiu", nginx_subiu)]
            .into_iter()
            .filter(|(_, r)| !r.as_ref().is_err_and(|e| e.contains("acabou de mudar")))
            .collect();
        assert!(abriria_o_errado.is_empty(), "{abriria_o_errado:?}");
    }

    #[test]
    fn link_sai_da_linha_do_tunel_no_log_json() {
        let log = r#"{"lvl":"info","msg":"no configuration paths supplied"}
nada que seja json
{"lvl":"info","msg":"started tunnel","obj":"tunnels","name":"command_line","addr":"http://127.0.0.1:80","url":"https://abc-123.ngrok-free.app"}"#;
        assert_eq!(link_no_log(log).as_deref(), Some("https://abc-123.ngrok-free.app"));
        assert_eq!(link_no_log(r#"{"url":"http://sem-https"}"#), None);
    }
}
