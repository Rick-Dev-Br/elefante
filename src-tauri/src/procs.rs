// Painel de Processos: comandos por projeto (php artisan serve, npm run dev, queue:work...) que você liga e desliga.
// Ficam em <app_data>/procs.json; cada um roda com php/node/composer do Elefante no PATH e grava <logs>/proc-<id>.log.
use super::*;

#[derive(Serialize, Deserialize, Clone)]
pub struct Proc {
    pub id: String,
    pub name: String,
    pub cmd: String,
    pub cwd: String,
    #[serde(default)] // procs.json de antes deste campo: nenhum sobe sozinho
    pub autorun: bool, // sobe com o "Iniciar ambiente" (e ao abrir, com "Iniciar os serviços sozinho"), depois dos serviços
}

#[derive(Serialize)]
pub struct ProcView {
    id: String,
    name: String,
    cmd: String,
    cwd: String,
    autorun: bool,
    running: bool,
}

fn file(home: &Path) -> PathBuf {
    home.join("procs.json")
}

pub fn load(home: &Path) -> Vec<Proc> {
    fs::read_to_string(file(home))
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn save(home: &Path, v: &[Proc]) -> Result<(), String> {
    gravar_atomico(&file(home), &serde_json::to_string_pretty(v).unwrap()).map_err(|e| e.to_string())
}

fn key(id: &str) -> String {
    format!("proc:{id}")
}

pub fn is_running(st: &App, id: &str) -> bool {
    running(st, &key(id))
}

// O texto é de um comando que já terminou bem (um build rápido): sem ele, a tela não mostraria que rodou.
pub fn start_proc(st: &App, id: &str) -> Result<Option<String>, String> {
    // a abertura e o "Iniciar ambiente" podem pedir juntos: o 2º subiria outro igual, que o Parar não alcança
    if !st.iniciando.lock().unwrap().insert(key(id)) {
        return Ok(None);
    }
    let r = iniciar_proc(st, id);
    st.iniciando.lock().unwrap().remove(&key(id));
    r
}

fn iniciar_proc(st: &App, id: &str) -> Result<Option<String>, String> {
    let p = load(&st.home).into_iter().find(|p| p.id == id).ok_or("Processo não encontrado.")?;
    if is_running(st, id) {
        return Ok(None);
    }
    if !Path::new(&p.cwd).is_dir() {
        return Err(format!("A pasta do processo não existe: {}", p.cwd));
    }
    let c = cfg_da_pasta(&load_cfg(&st.home), &p.cwd); // na pasta de um site com PHP próprio, o php dele
    let logs = st.home.join("logs");
    fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    // raw_arg: o cmd /c precisa receber a linha de comando do jeito que você digitou (aspas, &&, etc.)
    let mut cmd = Command::new("cmd");
    cmd.raw_arg(format!("/c {}", p.cmd)).env("PATH", tool_path(&c)).envs(openssl_env(&c)).env(SMTP_DO_SENDMAIL, smtp_mailpit(&c)).current_dir(&p.cwd);
    let log = logs.join(format!("proc-{id}.log"));
    let mut ch = lancar(cmd, &log)?;
    if let Err(e) = esperar(&mut ch, &log, &[], Duration::from_millis(1500)) {
        return if ch.wait().is_ok_and(|s| s.success()) { Ok(Some(format!("\"{}\" terminou com sucesso. A saída está no log.", p.name))) } else { Err(e) };
    }
    st.procs.lock().unwrap().insert(key(id), ch);
    Ok(None)
}

pub fn stop_proc(st: &App, id: &str) {
    do_stop(st, &key(id));
}

// Sobe os marcados, um por um: o que falhar não impede os outros e vira uma mensagem só, no fim.
pub fn start_autorun(st: &App) -> Result<(), String> {
    let erros: Vec<String> = load(&st.home)
        .into_iter()
        .filter(|p| p.autorun)
        .filter_map(|p| start_proc(st, &p.id).err().map(|e| format!("O processo \"{}\" ficou parado. {e}", p.name)))
        .collect();
    if erros.is_empty() { Ok(()) } else { Err(erros.join("\n")) }
}

pub fn stop_all(st: &App) {
    let ids: Vec<String> = st.procs.lock().unwrap().keys().filter(|k| k.starts_with("proc:")).cloned().collect();
    for k in ids {
        do_stop(st, &k);
    }
}

#[tauri::command(async)]
pub fn procs_list(st: State<App>) -> Vec<ProcView> {
    load(&st.home)
        .into_iter()
        .map(|p| {
            let r = is_running(&st, &p.id);
            ProcView { id: p.id, name: p.name, cmd: p.cmd, cwd: p.cwd, autorun: p.autorun, running: r }
        })
        .collect()
}

#[tauri::command(async)]
pub fn proc_save(st: State<App>, name: String, cmd: String, cwd: String, autorun: bool) -> Result<String, String> {
    let (name, cmd, cwd) = (name.trim().to_string(), cmd.trim().to_string(), cwd.trim().to_string());
    if name.is_empty() || cmd.is_empty() {
        return Err("Preencha o nome e o comando.".into());
    }
    if !Path::new(&cwd).is_dir() {
        return Err(format!("A pasta não existe: {cwd}"));
    }
    let mut v = load(&st.home);
    // id curto e único a partir do relógio
    let id = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
    v.push(Proc { id: id.clone(), name, cmd, cwd, autorun });
    save(&st.home, &v)?;
    Ok(id)
}

#[tauri::command(async)]
pub fn proc_delete(st: State<App>, id: String) -> Result<(), String> {
    stop_proc(&st, &id);
    let v: Vec<Proc> = load(&st.home).into_iter().filter(|p| p.id != id).collect();
    save(&st.home, &v)
}

#[tauri::command(async)]
pub fn proc_autorun(st: State<App>, id: String, on: bool) -> Result<(), String> {
    let mut v = load(&st.home);
    v.iter_mut().find(|p| p.id == id).ok_or("Este processo saiu da lista. Atualize a tela.")?.autorun = on;
    save(&st.home, &v)
}

// Botão "Iniciar ambiente" do Painel: a tela sobe os serviços um por um e depois chama este.
#[tauri::command(async)]
pub fn procs_iniciar_marcados(st: State<App>) -> Result<(), String> {
    start_autorun(&st)
}

// Botão "Parar ambiente" do Painel: todos os processos, também os ligados à mão.
#[tauri::command(async)]
pub fn procs_parar_todos(st: State<App>) {
    stop_all(&st)
}

#[tauri::command(async)]
pub fn proc_start(st: State<App>, id: String) -> Result<Option<String>, String> {
    start_proc(&st, &id)
}

#[tauri::command(async)]
pub fn proc_stop(st: State<App>, id: String) {
    stop_proc(&st, &id)
}

#[tauri::command(async)]
pub fn proc_log(st: State<App>, id: String) -> String {
    let f = st.home.join("logs").join(format!("proc-{}.log", id.replace(|ch: char| !ch.is_ascii_alphanumeric(), "")));
    if f.exists() { tail_n(&f, 12000) } else { "(sem saída ainda)".to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dois_pedidos_juntos_sobem_um_so_e_o_que_termina_bem_nao_e_erro() {
        let home = std::env::temp_dir().join(format!("elefante-teste-dois-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        let p = |id: &str, cmd: &str| Proc { id: id.into(), name: id.into(), cmd: cmd.into(), cwd: fwd(&home), autorun: false };
        save(&home, &[p("fica", "echo subiu >> vezes.txt & ping -n 30 127.0.0.1"), p("build", "echo pronto"), p("quebra", "exit 3")]).unwrap();
        let st = App::new(home.clone());
        let r = thread::scope(|s| [s.spawn(|| start_proc(&st, "fica")), s.spawn(|| start_proc(&st, "fica"))].map(|t| t.join().unwrap()));
        let vezes = fs::read_to_string(home.join("vezes.txt")).unwrap_or_default().lines().count();
        let rodando = is_running(&st, "fica");
        stop_proc(&st, "fica");
        let (build, quebra) = (start_proc(&st, "build"), start_proc(&st, "quebra"));
        let _ = fs::remove_dir_all(&home);
        assert_eq!((r, vezes, rodando), ([Ok(None), Ok(None)], 1, true));
        assert!(build.as_ref().is_ok_and(|t| t.as_ref().is_some_and(|t| t.contains("terminou com sucesso"))), "{build:?}");
        assert!(quebra.as_ref().is_err_and(|e| e.contains("Encerrou logo")), "{quebra:?}");
    }

    #[test]
    fn autorun_le_o_json_antigo_e_um_erro_nao_para_os_outros() {
        let home = std::env::temp_dir().join(format!("elefante-teste-autorun-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        // procs.json de antes do campo autorun
        fs::write(file(&home), r#"[{"id":"a","name":"Fila","cmd":"php artisan queue:work","cwd":"C:/nao-existe-elefante-1"}]"#).unwrap();
        assert!(!load(&home)[0].autorun, "sem o campo: não sobe sozinho");

        let sumiu = |id: &str, name: &str, autorun| Proc { id: id.into(), name: name.into(), cmd: "x".into(), cwd: format!("C:/nao-existe-elefante-{id}"), autorun };
        save(&home, &[sumiu("a", "Fila", true), sumiu("b", "Vite", false), sumiu("c", "API", true)]).unwrap();
        let st = App::new(home.clone());
        let e = start_autorun(&st).unwrap_err();
        assert!(e.contains("\"Fila\"") && e.contains("\"API\"") && !e.contains("Vite"), "os dois marcados tentam subir; o desmarcado fica de fora\n{e}");
        assert_eq!(e.lines().count(), 2);
        let _ = fs::remove_dir_all(&home);
    }
}
