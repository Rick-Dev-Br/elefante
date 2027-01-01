// Ferramentas do MariaDB do Elefante: listar, criar, copiar e apagar bancos, backup (manual e automático), importar .sql,
// ver as consultas e importar uma pasta de dados antiga (de outra instalação do MariaDB).
// Nada aqui apaga ou altera a pasta de dados antiga: ela é COPIADA pra uma pasta temporária e aberta lá.
use super::*;
use std::io::{BufRead, BufReader, BufWriter, Write};
use tauri::Emitter;

const MANTER_AUTOMATICOS: usize = 5;
const DIA: Duration = Duration::from_secs(24 * 60 * 60);

const SISTEMA: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

fn bin(c: &Cfg, exe: &str) -> PathBuf {
    Path::new(&c.bin).join("mysql").join(&c.mysql).join("bin").join(exe)
}

fn conn(port: u16) -> Vec<String> {
    vec!["--user=root".into(), "--host=127.0.0.1".into(), format!("--port={port}"), "--default-character-set=utf8mb4".into(), "--max-allowed-packet=1G".into()]
}

fn out(prog: &Path, args: &[String]) -> Result<String, String> {
    let o = Command::new(prog).args(args).creation_flags(NO_WINDOW).output().map_err(|e| format!("{}: {e}", prog.display()))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

// Pela entrada, e não por -e: o mysql.exe lê os argumentos no charset do Windows e estraga nome com acento.
fn sql(c: &Cfg, port: u16, q: &str) -> Result<String, String> {
    let exe = bin(c, "mysql.exe");
    let falha = |e: std::io::Error| format!("{}: {e}", exe.display());
    let mut ch = Command::new(&exe).args(conn(port)).args(["-N", "-B", "--skip-reconnect"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(NO_WINDOW).spawn().map_err(falha)?;
    let mut entrada = ch.stdin.take().unwrap(); // é piped
    let q = q.to_string();
    // em outra thread: a resposta pode encher a saída antes de a entrada acabar
    let escritor = thread::spawn(move || entrada.write_all(q.as_bytes()));
    let o = ch.wait_with_output().map_err(falha)?;
    let _ = escritor.join(); // o mysql que para num erro fecha a entrada: quem conta o motivo é o stderr
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).to_string())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

fn user_dbs(c: &Cfg, port: u16) -> Result<Vec<String>, String> {
    Ok(sql(c, port, "SHOW DATABASES")?
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|d| !d.is_empty() && !SISTEMA.contains(&d.as_str()))
        .collect())
}

// Um nome por banco: só o que o Windows não aceita em nome de arquivo (e o próprio %) vira %XX.
fn nome_arquivo(d: &str) -> String {
    d.chars().map(|ch| if ch.is_control() || r#"<>:"/\|?*%"#.contains(ch) { format!("%{:02X}", ch as u32) } else { ch.to_string() }).collect()
}

fn nome_ok(d: &str) -> bool {
    !d.is_empty() && d.len() <= 64 && d.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

// A config com a porta e os programas do MariaDB que está no ar: com a porta trocada nos Ajustes, a salva pode ser a de
// outro servidor.
// Sem um iniciado pelo Elefante, vale a salva (um MariaDB de fora).
pub fn cfg_banco(st: &App) -> Cfg {
    let c = load_cfg(&st.home);
    match no_ar(st, "mysql") {
        Some(s) => Cfg { mysql_port: s.mysql_port, bin: s.bin, mysql: s.mysql, ..c },
        None => c,
    }
}

// Vale o MariaDB iniciado pelo Elefante ou qualquer um respondendo na porta configurada.
fn precisa_mariadb(st: &App) -> Result<(), String> {
    // Nessa ordem: cada conexão de teste vira uma linha de aviso no log do MariaDB, e ele é o que o aviso de queda mostra.
    if running(st, "mysql") || porta_aberta(cfg_banco(st).mysql_port) { Ok(()) } else { Err("Inicie o MariaDB primeiro.".into()) }
}

// "InnoDB: ... The redo log was created with MariaDB 11.2.2" -> mensagem em português com as duas versões.
fn erro_servidor_temporario(log: &Path, c: &Cfg) -> String {
    let t = tail_n(log, 4000);
    if let Some(i) = t.find("created with MariaDB ") {
        if let Some(v) = maior_menor(&t[i + "created with MariaDB ".len()..]) {
            return format!(
                "Essa pasta foi criada pelo MariaDB {v}, mas o Elefante usa o {}. Só dá pra abrir pastas do mesmo número de versão.",
                maior_menor(&c.mysql).unwrap_or_else(|| c.mysql.clone())
            );
        }
    }
    format!("O servidor temporário não subiu:\n{}", tail(log))
}

#[derive(Serialize)]
pub struct Db {
    name: String,
    mb: f64,
}

#[derive(Serialize)]
pub struct Lista {
    servidor: String, // volta no pedido de apagar
    bancos: Vec<Db>,
}

// Qual MariaDB está respondendo: com dois na máquina, a mesma porta pode passar de um para o outro.
const SERVIDOR: &str = "MD5(CONCAT_WS(' ', @@hostname, @@port, @@datadir))";

fn servidor(c: &Cfg) -> Result<String, String> {
    sql(c, c.mysql_port, &format!("SELECT {SERVIDOR}")).map(|s| s.trim().to_string())
}

#[tauri::command(async)]
pub fn db_list(st: State<App>) -> Result<Lista, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    let servidor = servidor(&c)?;
    let nomes = user_dbs(&c, c.mysql_port)?;
    let tam = sql(&c, c.mysql_port, "SELECT table_schema, ROUND(SUM(data_length+index_length)/1024/1024,1) FROM information_schema.tables GROUP BY table_schema")?;
    let mut m: HashMap<String, f64> = HashMap::new();
    for l in tam.lines() {
        if let Some((n, s)) = l.split_once('\t') {
            m.insert(n.to_string(), s.trim().parse().unwrap_or(0.0));
        }
    }
    Ok(Lista { servidor, bancos: nomes.into_iter().map(|n| Db { mb: m.get(&n).copied().unwrap_or(0.0), name: n }).collect() })
}

// ---- backup ----

#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(pagina: u32, flags: u32, texto: *const u8, tam: i32, wide: *mut u16, tam_wide: i32) -> i32;
}

// O texto que, ao passar pelo charset do Windows, chega ao programa com os bytes UTF-8 de `s`.
fn utf8_no_argumento(s: &str) -> String {
    let mut w = vec![0u16; s.len()]; // nunca há mais letras que bytes
    let n = unsafe { MultiByteToWideChar(0, 0, s.as_ptr(), s.len() as i32, w.as_mut_ptr(), w.len() as i32) };
    String::from_utf16_lossy(&w[..n.max(0) as usize])
}

// O banco de onde o .sql saiu: o USE do começo do arquivo. O nome do arquivo não basta: nos backups antigos, loja-nova e
// loja_nova têm o mesmo.
fn banco_do_sql(arquivo: &Path) -> Option<String> {
    let mut r = BufReader::new(fs::File::open(arquivo).ok()?.take(8192));
    let mut linha = Vec::new();
    while r.read_until(b'\n', &mut linha).ok()? > 0 {
        if let Some(Cmd::Use(nome)) = comando(&linha) {
            return Some(nome);
        }
        linha.clear();
    }
    None
}

// Backup de um banco como .sql (o --databases põe o USE no arquivo; o `filtrar` sabe pular isso ao importar).
fn dump_um(c: &Cfg, d: &str, arquivo: &Path) -> Result<(), String> {
    // o mysqldump lê os argumentos no charset do Windows: ele grava com um nome simples, na pasta do arquivo
    let pasta = arquivo.parent().unwrap_or(Path::new("."));
    let tmp = pasta.join("dump.tmp");
    let rodar = |nome: &str| -> Result<(), String> {
        let o = Command::new(bin(c, "mysqldump.exe"))
            .args(conn(c.mysql_port))
            .args(["--single-transaction", "--routines", "--events", "--triggers", "--result-file=dump.tmp", "--databases", nome])
            .current_dir(pasta)
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if o.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
    };
    let r = if d.is_ascii() {
        rodar(d)
    } else {
        // o MariaDB mais novo já lê os argumentos em UTF-8, e nele o banco só existe com o nome direto
        match rodar(&utf8_no_argumento(d)) {
            Err(e) if e.contains("1049") => rodar(d),
            r => r,
        }
        // o Windows troca letra que o charset dele não tem por uma parecida, e outro banco pode ter esse nome
        .and_then(|()| if banco_do_sql(&tmp).as_deref() == Some(d) { Ok(()) } else { Err("o mysqldump leu outro nome de banco".into()) })
    };
    r.and_then(|()| fs::rename(&tmp, arquivo).map_err(|e| e.to_string())).map_err(|e| {
        let _ = fs::remove_file(&tmp); // arquivo pela metade não pode parecer um backup
        format!("O backup de '{d}' parou no meio: {e}")
    })
}

// Um .sql por banco numa pasta nova. Grava numa pasta parcial e só renomeia no fim: backup interrompido nunca aparece
// como se estivesse completo. Um banco com problema (ex.: view quebrada) não impede o backup dos outros, e o erro diz qual.
fn salvar_bancos(c: &Cfg, dbs: &[String], destino: &Path) -> Result<(), String> {
    let nome = destino.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let parcial = destino.with_file_name(format!(".parcial-{nome}"));
    fs::create_dir_all(&parcial).map_err(|e| format!("A pasta de backups ficou sem gravar ({e}). Confira o caminho em Ajustes: {}", fwd(&parcial)))?;
    let erros: Vec<String> = dbs.iter().filter_map(|d| dump_um(c, d, &parcial.join(format!("{}.sql", nome_arquivo(d)))).err()).collect();
    if erros.len() == dbs.len() {
        let _ = fs::remove_dir_all(&parcial);
        return Err(erros.join("\n"));
    }
    fs::rename(&parcial, destino).map_err(|e| e.to_string())?;
    if erros.is_empty() {
        Ok(())
    } else {
        Err(format!("Salvei {} de {} bancos em {}. Confira os que faltaram:\n{}", dbs.len() - erros.len(), dbs.len(), fwd(destino), erros.join("\n")))
    }
}

#[tauri::command(async)]
pub fn db_backup(st: State<App>) -> Result<String, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    let dbs = user_dbs(&c, c.mysql_port)?;
    if dbs.is_empty() {
        return Err("Não há bancos seus pra salvar (só os do sistema).".into());
    }
    let dir = Path::new(&c.backups).join(format!("db-{}", extras::stamp()));
    salvar_bancos(&c, &dbs, &dir)?;
    Ok(format!("{} banco(s) salvo(s) em {}", dbs.len(), fwd(&dir)))
}

fn banco_existe(c: &Cfg, d: &str) -> Result<(), String> {
    if user_dbs(c, c.mysql_port)?.iter().any(|x| x == d) {
        Ok(())
    } else {
        Err(format!("O banco '{d}' saiu da lista. Atualize a tela e tente de novo."))
    }
}

#[tauri::command(async)]
pub fn db_backup_um(st: State<App>, db: String) -> Result<String, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    banco_existe(&c, &db)?;
    let dir = Path::new(&c.backups).join(format!("db-{}", extras::stamp()));
    salvar_bancos(&c, std::slice::from_ref(&db), &dir)?;
    Ok(format!("Backup de '{db}' salvo em {}", fwd(&dir)))
}

#[derive(Serialize)]
pub struct ArquivoBackup {
    banco: String,
    caminho: String,
    mb: f64,
}

#[derive(Serialize)]
pub struct Backup {
    nome: String,
    tipo: &'static str, // automatico | manual | antes-de-apagar | antes-de-voltar
    quando: String,     // 08/11/2026 14:02
    mb: f64,
    arquivos: Vec<ArquivoBackup>,
}

#[derive(Serialize)]
pub struct Backups {
    pasta: String,
    auto: bool,
    mb: f64,
    lista: Vec<Backup>,
}

fn em_mb(bytes: u64) -> f64 {
    (bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0
}

// "auto-20261108-140230" -> "20261108-140230" (é o que ordena os backups)
fn carimbo(nome: &str) -> &str {
    let ini = nome.len().saturating_sub(15);
    let s = nome.get(ini..).unwrap_or("");
    let ok = s.len() == 15 && s.char_indices().all(|(i, ch)| if i == 8 { ch == '-' } else { ch.is_ascii_digit() });
    if ok { s } else { "" }
}

fn ler_backups(pasta: &Path) -> Vec<Backup> {
    let mut v: Vec<(String, Backup)> = fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let nome = e.file_name().to_string_lossy().to_string();
            let tipo = match nome.as_str() {
                n if n.starts_with("auto-") => "automatico",
                n if n.starts_with("db-") => "manual",
                n if n.starts_with("antes-de-apagar-") => "antes-de-apagar",
                n if n.starts_with("antes-de-voltar-") => "antes-de-voltar",
                _ => return None, // inclui as pastas .parcial-
            };
            let mut arquivos: Vec<ArquivoBackup> = fs::read_dir(e.path())
                .into_iter()
                .flatten()
                .flatten()
                .filter(|a| a.path().extension().is_some_and(|x| x == "sql"))
                .map(|a| ArquivoBackup {
                    banco: banco_do_sql(&a.path()).or_else(|| Some(a.path().file_stem()?.to_string_lossy().to_string())).unwrap_or_default(),
                    caminho: win_path(&a.path()),
                    mb: em_mb(a.metadata().map(|m| m.len()).unwrap_or(0)),
                })
                .collect();
            arquivos.sort_by(|a, b| a.banco.cmp(&b.banco));
            let s = carimbo(&nome).to_string();
            let quando = if s.is_empty() { nome.clone() } else { format!("{}/{}/{} {}:{}", &s[6..8], &s[4..6], &s[..4], &s[9..11], &s[11..13]) };
            let mb = (arquivos.iter().map(|a| a.mb).sum::<f64>() * 10.0).round() / 10.0;
            Some((s, Backup { nome, tipo, quando, mb, arquivos }))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0)); // mais novo primeiro
    v.into_iter().map(|(_, b)| b).collect()
}

#[tauri::command(async)]
pub fn db_backups(st: State<App>) -> Backups {
    let c = load_cfg(&st.home);
    let lista = ler_backups(Path::new(&c.backups));
    let mb = (lista.iter().map(|b| b.mb).sum::<f64>() * 10.0).round() / 10.0;
    Backups { pasta: c.backups, auto: c.backup_auto, mb, lista }
}

#[tauri::command(async)]
pub fn db_abrir_backups(st: State<App>) -> Result<(), String> {
    let c = load_cfg(&st.home);
    fs::create_dir_all(&c.backups).map_err(|e| format!("A pasta de backups ficou sem criar ({e}). Confira o caminho em Ajustes."))?;
    explorer(&c.backups)
}

// Pastas auto-<data> da mais antiga para a mais nova (a data no nome ordena).
fn automaticos(pasta: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir() && e.file_name().to_string_lossy().starts_with("auto-"))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

// Sem automático ainda, ou o último tem mais de 24 h.
fn precisa_automatico(pasta: &Path) -> bool {
    automaticos(pasta)
        .last()
        .and_then(|p| fs::metadata(p).and_then(|m| m.modified()).ok())
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|idade| idade >= DIA)
}

// Só as pastas auto-: backup manual e o de antes de apagar nunca saem daqui. Fica também a última com cada um de `bancos`:
// se o backup de um deles vem falhando, ela pode ser a única cópia dele.
fn limpar_automaticos(pasta: &Path, manter: usize, bancos: &[String]) {
    let v = automaticos(pasta);
    let velhas = &v[..v.len().saturating_sub(manter)];
    if velhas.is_empty() {
        return;
    }
    let backups = ler_backups(pasta);
    let ultima = |d: &String| backups.iter().find(|b| b.tipo == "automatico" && b.arquivos.iter().any(|a| a.banco == *d));
    let ficam: Vec<PathBuf> = bancos.iter().filter_map(ultima).map(|b| pasta.join(&b.nome)).collect();
    for p in velhas.iter().filter(|p| !ficam.contains(p)) {
        let _ = fs::remove_dir_all(p);
    }
}

fn backup_automatico(c: &Cfg) -> Result<(), String> {
    let dbs = user_dbs(c, c.mysql_port)?;
    if dbs.is_empty() {
        return Ok(());
    }
    let pasta = Path::new(&c.backups);
    let r = salvar_bancos(c, &dbs, &pasta.join(format!("auto-{}", extras::stamp())));
    limpar_automaticos(pasta, MANTER_AUTOMATICOS, &dbs); // também com um banco falhando: sem isso as pastas só cresciam
    r
}

// ponytail: sem compressão (5 cópias ocupam 5x o tamanho dos dumps); comprimir se o espaço apertar
pub fn vigiar_backup(app: AppHandle) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(60)); // não pesa na abertura do app e dá tempo do MariaDB subir
        let st = app.state::<App>();
        let c = cfg_banco(&st);
        if !c.backup_auto || !running(&st, "mysql") || !precisa_automatico(Path::new(&c.backups)) {
            continue;
        }
        if let Err(e) = backup_automatico(&c) {
            menu::erro(&app, &format!("O backup automático dos bancos parou. Ele tenta de novo em 24 h; para salvar agora, use Backup de todos em Bancos de dados.\n\n{e}"));
            thread::sleep(DIA);
        }
    });
}

// ---- criar, copiar e apagar ----

fn validar_novo(c: &Cfg, db: &str) -> Result<(), String> {
    if !nome_ok(db) {
        return Err("Para o nome do banco, use letras, números e _ (até 64).".into());
    }
    if user_dbs(c, c.mysql_port)?.iter().any(|d| d == db) {
        return Err(format!("Já existe um banco chamado '{db}'. Escolha outro nome (ou apague o existente antes)."));
    }
    Ok(())
}

#[tauri::command(async)]
pub fn db_criar(st: State<App>, db: String) -> Result<String, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    validar_novo(&c, &db)?;
    sql(&c, c.mysql_port, &format!("CREATE DATABASE `{db}` CHARACTER SET utf8mb4"))?;
    Ok(format!("Banco '{db}' criado."))
}

fn aviso_de(app: &AppHandle) -> impl FnMut(u8) + Send + 'static {
    let app = app.clone();
    move |pct| {
        let _ = app.emit("import-progresso", pct);
    }
}

#[tauri::command(async)]
pub fn db_copiar(app: AppHandle, st: State<App>, origem: String, novo: String) -> Result<String, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    banco_existe(&c, &origem)?;
    validar_novo(&c, &novo)?;
    let dir = st.home.join(format!("copia-{}", extras::stamp()));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let arq = dir.join("copia.sql");
    let r = dump_um(&c, &origem, &arq).and_then(|()| importar_novo(&c, &arq, &novo, aviso_de(&app)));
    let _ = fs::remove_dir_all(&dir);
    r.map(|()| format!("'{origem}' copiado para '{novo}'."))
}

fn outro_servidor(db: &str) -> String {
    format!("O banco '{db}' continua aqui: quem responde agora é outro MariaDB, e não o da lista que estava na tela. Atualize a lista, confira e apague de novo.")
}

// Confere o servidor na mesma conexão do DROP: entre o backup e ele, a porta pode passar para outro MariaDB. O SELECT dá
// o erro 1242 se for outro, e o mysql para no primeiro erro.
fn apagar(c: &Cfg, da_lista: &str, db: &str) -> Result<(), String> {
    let q = format!("SELECT IF({SERVIDOR}='{}', 1, (SELECT 1 UNION SELECT 2)); DROP DATABASE `{}`", da_lista.replace('\'', ""), db.replace('`', "``"));
    sql(c, c.mysql_port, &q).map(|_| ()).map_err(|e| if e.contains("ERROR 1242") { outro_servidor(db) } else { e })
}

// Só apaga no servidor da lista que a pessoa viu, e depois que o backup de segurança terminou. Devolve a pasta dele.
fn apagar_com_backup(c: &Cfg, da_lista: &str, db: &str) -> Result<PathBuf, String> {
    if servidor(c)? != da_lista {
        return Err(outro_servidor(db));
    }
    banco_existe(c, db)?;
    let dir = Path::new(&c.backups).join(format!("antes-de-apagar-{}-{}", nome_arquivo(db), extras::stamp()));
    salvar_bancos(c, &[db.to_string()], &dir).map_err(|e| format!("O banco '{db}' continua aqui, porque o backup de segurança parou antes de apagar.\n{e}"))?;
    apagar(c, da_lista, db)?;
    Ok(dir)
}

#[tauri::command(async)]
pub fn db_apagar(st: State<App>, servidor: String, db: String) -> Result<String, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    let dir = apagar_com_backup(&c, &servidor, &db)?;
    Ok(format!("Banco '{db}' apagado. A cópia de segurança ficou em {}", fwd(&dir)))
}

// ---- voltar um banco para um backup dele ----

fn recriar(c: &Cfg, db: &str, charset: &str, arq: &Path, aviso: impl FnMut(u8) + Send + 'static) -> Result<(), String> {
    let arquivo = fs::File::open(arq).map_err(|e| e.to_string())?;
    let nome = db.replace('`', "``");
    sql(c, c.mysql_port, &format!("DROP DATABASE IF EXISTS `{nome}`; CREATE DATABASE `{nome}` {charset}"))?;
    importar(c, db, arquivo, aviso)
}

// O banco de agora é salvo antes de sair. Se o backup escolhido não entrar inteiro, ele volta desse salvamento.
fn voltar(c: &Cfg, da_lista: &str, db: &str, arq: &Path, aviso: impl FnMut(u8) + Send + 'static) -> Result<PathBuf, String> {
    if servidor(c)? != da_lista {
        return Err(outro_servidor(db));
    }
    banco_existe(c, db)?;
    if !arq.is_file() {
        return Err("Esse backup saiu da pasta. Atualize a tela e escolha outro.".into());
    }
    // sem isso, um banco latin1 voltaria como utf8mb4 e as tabelas novas nasceriam com outro charset
    let charset = sql(c, c.mysql_port, &format!("SELECT CONCAT('CHARACTER SET ', DEFAULT_CHARACTER_SET_NAME, ' COLLATE ', DEFAULT_COLLATION_NAME) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME='{}'", db.replace('\\', "\\\\").replace('\'', "''")))?;
    let dir = Path::new(&c.backups).join(format!("antes-de-voltar-{}-{}", nome_arquivo(db), extras::stamp()));
    salvar_bancos(c, &[db.to_string()], &dir).map_err(|e| format!("O banco '{db}' continua como estava, porque o backup de segurança parou antes de voltar.\n{e}"))?;
    apagar(c, da_lista, db)?;
    if let Err(e) = recriar(c, db, charset.trim(), arq, aviso) {
        let salvo = dir.join(format!("{}.sql", nome_arquivo(db)));
        return Err(match recriar(c, db, charset.trim(), &salvo, |_| {}) {
            Ok(()) => format!("Esse backup não entrou inteiro, e o banco '{db}' ficou como estava antes. Escolha outro backup.\n{e}"),
            Err(e2) => format!("Esse backup não entrou inteiro. O banco '{db}' de antes está salvo em {}: use Restaurar nele.\n{e}\n{e2}", fwd(&dir)),
        });
    }
    Ok(dir)
}

#[tauri::command(async)]
pub fn db_voltar(app: AppHandle, st: State<App>, servidor: String, db: String, caminho: String) -> Result<String, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    // só um backup da lista, e só no banco de onde ele saiu
    if !ler_backups(Path::new(&c.backups)).iter().flat_map(|b| &b.arquivos).any(|a| a.caminho == caminho && a.banco == db) {
        return Err("Esse backup saiu da pasta. Atualize a tela e escolha outro.".into());
    }
    let dir = voltar(&c, &servidor, &db, Path::new(&caminho), aviso_de(&app))?;
    Ok(format!("'{db}' voltou para o backup. O que estava nele antes ficou salvo em {}", fwd(&dir)))
}

// ---- comparar a estrutura de dois bancos ----

#[derive(Default, Debug)]
struct Tabela {
    criar: String,
    colunas: Vec<(String, String)>,     // na ordem da tabela: (`nome`, definição)
    chaves: BTreeMap<String, String>,   // como se apaga ("KEY `x`") -> a linha inteira
    opcoes: String,
}

// O -B do mysql escreve a quebra de linha como \n, o tab como \t e a barra como \\.
fn sem_escape(s: &str) -> String {
    let (mut o, mut it) = (String::new(), s.chars());
    while let Some(ch) = it.next() {
        match (ch, if ch == '\\' { it.next() } else { None }) {
            ('\\', Some('n')) => o.push('\n'),
            ('\\', Some('t')) => o.push('\t'),
            ('\\', Some('0')) => o.push('\0'),
            ('\\', Some(x)) => o.push(x),
            _ => o.push(ch),
        }
    }
    o
}

// "`nome` resto" -> ("`nome`", "resto"), com a crase dobrada dentro do nome
fn nome_e_resto(s: &str) -> Option<(&str, &str)> {
    let b = s.as_bytes();
    let mut i = 1;
    while b.first() == Some(&b'`') && i < b.len() {
        if b[i] == b'`' {
            if b.get(i + 1) != Some(&b'`') {
                return Some((&s[..=i], s[i + 1..].trim_start()));
            }
            i += 1;
        }
        i += 1;
    }
    None
}

fn ler_tabela(criar: &str) -> Tabela {
    let mut t = Tabela::default();
    let linhas: Vec<&str> = criar.lines().collect();
    let fim = linhas.iter().rposition(|l| l.starts_with(')')).unwrap_or(linhas.len().saturating_sub(1));
    for l in linhas.iter().take(fim).skip(1) {
        let l = l.trim().trim_end_matches(',');
        if let Some((nome, def)) = nome_e_resto(l) {
            t.colunas.push((nome.into(), def.into()));
        } else if l.starts_with("PRIMARY KEY") {
            t.chaves.insert("PRIMARY KEY".into(), l.into());
        } else if let Some((antes, nome)) = l.find('`').and_then(|i| Some((&l[..i], nome_e_resto(&l[i..])?))) {
            let tipo = if !antes.starts_with("CONSTRAINT") { "KEY" } else if nome.1.starts_with("FOREIGN KEY") { "FOREIGN KEY" } else { "CONSTRAINT" };
            t.chaves.insert(format!("{tipo} {}", nome.0), l.into());
        }
    }
    // o contador do AUTO_INCREMENT é dado, não estrutura
    t.opcoes = linhas.get(fim..).unwrap_or_default().join(" ").trim_start_matches(')').split_whitespace().filter(|p| !p.starts_with("AUTO_INCREMENT=")).collect::<Vec<_>>().join(" ");
    t.criar = format!("{}\n) {}", linhas[..fim].join("\n"), t.opcoes);
    t
}

fn estrutura(c: &Cfg, db: &str) -> Result<BTreeMap<String, Tabela>, String> {
    let nomes = sql(c, c.mysql_port, &format!("SHOW FULL TABLES FROM `{}` WHERE Table_type='BASE TABLE'", db.replace('`', "``")))?;
    let q: String = nomes
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(n, _)| format!("SHOW CREATE TABLE `{}`.`{}`;\n", db.replace('`', "``"), sem_escape(n).replace('`', "``")))
        .collect();
    let criar = sql(c, c.mysql_port, &q)?;
    Ok(criar.lines().filter_map(|l| l.split_once('\t')).map(|(nome, criar)| (sem_escape(nome), ler_tabela(&sem_escape(criar)))).collect())
}

fn charset(opcoes: &str) -> Vec<&str> {
    opcoes.split_whitespace().filter(|p| p.starts_with("CHARSET=") || p.starts_with("COLLATE=")).collect()
}

// Coluna de texto sem charset próprio
fn usa_o_da_tabela(def: &str) -> bool {
    let tipo = def.split(|ch: char| !ch.is_ascii_alphabetic()).next().unwrap_or_default();
    ["char", "varchar", "tinytext", "text", "mediumtext", "longtext", "enum", "set"].contains(&tipo) && !def.contains(" CHARACTER SET ")
}

// "decimal(10,2) unsigned NOT NULL" -> "decimal(10,2) unsigned". O espaço dentro de um enum fica entre aspas.
fn tipo(def: &str) -> &str {
    let mut aspas = false;
    let fim = def.find(|ch: char| {
        aspas ^= ch == '\'';
        ch == ' ' && !aspas
    });
    let t = &def[..fim.unwrap_or(def.len())];
    if def[t.len()..].starts_with(" unsigned") { &def[..t.len() + " unsigned".len()] } else { t }
}

// Trocar o tipo da coluna pode cortar o que está nela? Só o mesmo tipo com um tamanho único maior é seguro:
// decimal(10,2) para decimal(10,4) tira dois algarismos antes da vírgula.
fn pode_cortar(de: &str, para: &str) -> bool {
    let (de, para) = (tipo(de), tipo(para));
    let tamanho = |t: &str| t.split_once('(').and_then(|(base, n)| Some((base.to_string(), n.strip_suffix(')')?.parse::<u32>().ok()?)));
    let cresce = tamanho(de).zip(tamanho(para)).is_some_and(|((a, n), (b, m))| a == b && m >= n);
    de != para && !cresce
}

// O SQL que deixa `alvo` com a estrutura de `modelo`. O que só existe no alvo vem comentado: apagar perde dados, e uma
// coluna renomeada aparece como uma nova mais uma que sobrou. A troca de tipo que pode cortar dados leva um aviso em cima.
fn diferenca(modelo: &BTreeMap<String, Tabela>, alvo: &BTreeMap<String, Tabela>) -> Vec<String> {
    let id = |n: &str| format!("`{}`", n.replace('`', "``"));
    // um nome com quebra de linha sairia do comentário e viraria comando
    let comentado = |sql: String| format!("-- {}", sql.replace(['\n', '\r'], " "));
    // `tabela` -> as colunas de texto que vão para o charset do modelo. O da tabela só vale para coluna nova: as que já
    // existem guardam o de antes, e entram uma a uma
    let texto: BTreeMap<String, Vec<&String>> = modelo
        .iter()
        .filter(|(n, m)| alvo.get(*n).is_some_and(|a| charset(&m.opcoes) != charset(&a.opcoes)))
        .map(|(n, m)| (id(n), m.colunas.iter().filter(|(_, d)| usa_o_da_tabela(d)).map(|(c, _)| c).collect()))
        .collect();
    let tem = |t: &str, colunas: &str| texto.get(t).is_some_and(|l| l.iter().any(|c| colunas.contains(c.as_str())));
    // o MariaDB não troca o charset de uma coluna com chave estrangeira: ela sai antes de tudo e volta no fim
    let soltas: Vec<(&String, &String, &String)> = alvo
        .iter()
        .flat_map(|(n, a)| a.chaves.iter().map(move |(k, l)| (n, k, l)))
        .filter(|(n, _, l)| l.split_once(" REFERENCES ").is_some_and(|(de, para)| tem(&id(n), de) || nome_e_resto(para).is_some_and(|(t, colunas)| tem(t, colunas))))
        .collect();
    let mut v: Vec<String> = soltas.iter().map(|(n, k, _)| format!("ALTER TABLE {} DROP {k};", id(n))).collect();
    for (nome, m) in modelo {
        let t = id(nome);
        let solta = |k: &String| soltas.iter().any(|(n, x, _)| *n == nome && *x == k);
        let Some(a) = alvo.get(nome) else {
            v.push(format!("{};", m.criar));
            continue;
        };
        // antes das colunas: coluna sem charset próprio usa o da tabela
        if m.opcoes != a.opcoes {
            v.push(format!("ALTER TABLE {t} {};", m.opcoes));
        }
        let mudou = |k: &&String| m.chaves.get(*k).is_some_and(|l| a.chaves[*k] != *l);
        // a FK sai num comando próprio: o MariaDB não troca uma de mesmo nome no mesmo ALTER
        let fks: Vec<String> = a.chaves.keys().filter(mudou).filter(|k| k.starts_with("FOREIGN") && !solta(k)).map(|k| format!("  DROP {k}")).collect();
        if !fks.is_empty() {
            v.push(format!("ALTER TABLE {t}\n{};", fks.join(",\n")));
        }
        let mut p: Vec<String> = a.chaves.keys().filter(mudou).filter(|k| !k.starts_with("FOREIGN")).map(|k| format!("  DROP {k}")).collect();
        let mut antes = "FIRST".to_string();
        for (col, def) in &m.colunas {
            match a.colunas.iter().find(|(n, _)| n.eq_ignore_ascii_case(col)) {
                None => p.push(format!("  ADD COLUMN {col} {def} {antes}")),
                Some((_, d)) if d != def || texto.get(&t).is_some_and(|l| l.contains(&col)) => {
                    let aviso = if pode_cortar(d, def) {
                        format!("  {}\n", comentado(format!("ATENÇÃO: {col} passa de {} para {}. O que não couber pode ser cortado: faça um backup antes.", tipo(d), tipo(def))))
                    } else {
                        String::new()
                    };
                    p.push(format!("{aviso}  MODIFY COLUMN {col} {def}"));
                }
                _ => {}
            }
            antes = format!("AFTER {col}");
        }
        p.extend(m.chaves.iter().filter(|(k, l)| a.chaves.get(*k) != Some(*l) && !solta(k)).map(|(_, l)| format!("  ADD {l}")));
        if !p.is_empty() {
            v.push(format!("ALTER TABLE {t}\n{};", p.join(",\n")));
        }
        v.extend(a.colunas.iter().filter(|(n, _)| !m.colunas.iter().any(|(x, _)| x.eq_ignore_ascii_case(n))).map(|(n, _)| comentado(format!("ALTER TABLE {t} DROP COLUMN {n};"))));
        v.extend(a.chaves.keys().filter(|k| !m.chaves.contains_key(*k)).map(|k| comentado(format!("ALTER TABLE {t} DROP {k};"))));
    }
    v.extend(soltas.iter().map(|(n, k, l)| format!("ALTER TABLE {} ADD {};", id(n), modelo.get(*n).and_then(|m| m.chaves.get(*k)).unwrap_or(l))));
    v.extend(alvo.keys().filter(|k| !modelo.contains_key(*k)).map(|k| comentado(format!("DROP TABLE {};", id(k)))));
    v
}

#[derive(Serialize)]
pub struct Comparacao {
    mudancas: usize, // comandos que rodam
    sobras: usize,   // comentados: o que só existe no alvo
    sql: String,
}

// Só lê os dois bancos: o SQL é para você conferir e rodar.
#[tauri::command(async)]
pub fn db_comparar(st: State<App>, modelo: String, alvo: String) -> Result<Comparacao, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    if modelo == alvo {
        return Err("Escolha dois bancos diferentes para comparar.".into());
    }
    banco_existe(&c, &modelo)?;
    banco_existe(&c, &alvo)?;
    let v = diferenca(&estrutura(&c, &modelo)?, &estrutura(&c, &alvo)?);
    let sobras = v.iter().filter(|s| s.starts_with("--")).count();
    let mudancas = v.len() - sobras;
    let corpo = v.join("\n\n");
    // tabela nova pode apontar para outra que vem depois
    let sql = if mudancas > 0 { format!("SET FOREIGN_KEY_CHECKS=0;\n\n{corpo}\n\nSET FOREIGN_KEY_CHECKS=1;\n") } else { corpo };
    Ok(Comparacao { mudancas, sobras, sql })
}

// ---- raio-X: grava as consultas de um trecho de uso e agrupa as iguais ----
// Usa o registro de lentas com o limite em zero, que traz o tempo e as linhas lidas de cada consulta.

pub const RAIO_X: &str = "mysql-raiox.log";
static RAIO_X_VOLTA: Mutex<Option<String>> = Mutex::new(None); // o SET GLOBAL que devolve a configuração de antes

fn raiox_ligado(c: &Cfg) -> Result<bool, String> {
    Ok(sql(c, c.mysql_port, "SELECT @@global.slow_query_log, @@global.slow_query_log_file")?.trim().split_once('\t').is_some_and(|(on, f)| on == "1" && f.ends_with(RAIO_X)))
}

fn raiox_ligar(c: &Cfg, logs: &Path) -> Result<(), String> {
    let mut volta = RAIO_X_VOLTA.lock().unwrap_or_else(|e| e.into_inner());
    if raiox_ligado(c)? {
        return Ok(());
    }
    let antes = sql(c, c.mysql_port, "SELECT CONCAT('SET GLOBAL slow_query_log=0; SET GLOBAL slow_query_log_file=', QUOTE(@@global.slow_query_log_file), '; SET GLOBAL long_query_time=', @@global.long_query_time, '; SET GLOBAL min_examined_row_limit=', @@global.min_examined_row_limit, '; SET GLOBAL log_slow_filter=', QUOTE(@@global.log_slow_filter), '; SET GLOBAL log_output=', QUOTE(@@global.log_output), '; SET GLOBAL slow_query_log=', @@global.slow_query_log)")?;
    let _ = fs::remove_file(logs.join(RAIO_X));
    let arq = fwd(&logs.join(RAIO_X)).replace('\'', "''");
    *volta = Some(sem_escape(antes.trim()));
    sql(c, c.mysql_port, &format!("SET GLOBAL log_output='FILE'; SET GLOBAL slow_query_log=0; SET GLOBAL slow_query_log_file='{arq}'; SET GLOBAL min_examined_row_limit=0; SET GLOBAL log_slow_filter=''; SET GLOBAL long_query_time=0; SET GLOBAL slow_query_log=1")).map(|_| ())
}

#[derive(Serialize, Default, Debug, Clone)]
pub struct Consulta {
    sql: String, // sem os valores
    vezes: u32,
    na_pagina: u32, // quantas vezes na mesma conexão: no PHP, uma conexão costuma ser uma página
    ms: f64,
    pior_ms: f64,
    lidas: u64, // linhas lidas na pior execução
    devolvidas: u64,
}

#[derive(Serialize)]
pub struct RaioX {
    total: u32,
    ms: f64,
    paginas: usize,
    consultas: Vec<Consulta>,
}

// Troca os valores por ? e junta listas, para a mesma consulta com outro id cair no mesmo grupo.
fn sem_valores(q: &str) -> String {
    let ch: Vec<char> = q.chars().collect();
    let (mut o, mut i) = (String::new(), 0);
    while i < ch.len() {
        let c = ch[i];
        if c == '`' {
            let fim = ch[i + 1..].iter().position(|x| *x == '`').map_or(ch.len(), |p| i + p + 2);
            o.extend(&ch[i..fim]);
            i = fim;
        } else if c == '\'' || c == '"' {
            i += 1;
            while i < ch.len() && !(ch[i] == c && ch.get(i + 1) != Some(&c)) {
                i += if ch[i] == '\\' || ch[i] == c { 2 } else { 1 };
            }
            i += 1;
            o.push('?');
        } else if c == '/' && ch.get(i + 1) == Some(&'*') {
            i += 2;
            while i < ch.len() && !(ch[i] == '*' && ch.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if c.is_ascii_digit() && !o.ends_with(|x: char| x.is_alphanumeric() || x == '_') {
            while i < ch.len() && (ch[i].is_ascii_alphanumeric() || ch[i] == '.') {
                i += 1;
            }
            o.push('?');
        } else if c.is_whitespace() {
            i += 1;
            if !o.ends_with(' ') {
                o.push(' ');
            }
        } else {
            i += 1;
            o.push(c);
        }
    }
    let mut o = o.replace("-?", "?");
    for (de, para) in [(" ,", ","), ("?, ?", "?"), ("?,?", "?"), ("( ?", "(?"), ("? )", "?)"), ("(?), (?)", "(?)"), ("(?),(?)", "(?)")] {
        while o.contains(de) {
            o = o.replace(de, para);
        }
    }
    o.trim().trim_end_matches(';').trim().to_string()
}

fn conta_no_raiox(q: &str) -> bool {
    let up = q.trim_start_matches('(').trim_start().to_ascii_uppercase();
    ["SELECT", "INSERT", "UPDATE", "DELETE", "REPLACE", "WITH", "CALL"].iter().any(|v| up.starts_with(v)) && !up.contains("@@") && !up.contains("INFORMATION_SCHEMA")
}

fn analisar(r: impl BufRead) -> RaioX {
    #[derive(Default)]
    struct Item {
        conexao: u64,
        ms: f64,
        lidas: u64,
        devolvidas: u64,
        sql: String,
    }
    let mut grupos: HashMap<String, (Consulta, HashMap<u64, u32>)> = HashMap::new();
    let (mut atual, mut dentro, mut conexoes) = (Item::default(), false, HashSet::new());
    let mut fechar = |it: &mut Item| {
        let it = std::mem::take(it);
        if !conta_no_raiox(it.sql.trim()) {
            return;
        }
        conexoes.insert(it.conexao);
        let chave = sem_valores(&it.sql);
        let (g, por_conexao) = grupos.entry(chave.clone()).or_default();
        g.sql = chave;
        g.vezes += 1;
        g.ms += it.ms;
        g.pior_ms = g.pior_ms.max(it.ms);
        if it.lidas >= g.lidas {
            (g.lidas, g.devolvidas) = (it.lidas, it.devolvidas);
        }
        let n = por_conexao.entry(it.conexao).or_default();
        *n += 1;
        g.na_pagina = g.na_pagina.max(*n);
    };
    for l in r.split(b'\n').map_while(Result::ok) {
        let l = String::from_utf8_lossy(&l);
        let l = l.trim_end_matches('\r');
        if l.starts_with("# User@Host:") {
            fechar(&mut atual);
            dentro = true;
        } else if let Some(cab) = l.strip_prefix("# ") {
            let p: Vec<&str> = cab.split_whitespace().collect();
            for par in p.windows(2) {
                match par[0] {
                    "Thread_id:" => atual.conexao = par[1].parse().unwrap_or(0),
                    "Query_time:" => atual.ms = par[1].parse::<f64>().unwrap_or(0.0) * 1000.0,
                    "Rows_examined:" => atual.lidas = par[1].parse().unwrap_or(0),
                    "Rows_sent:" => atual.devolvidas = par[1].parse().unwrap_or(0),
                    _ => {}
                }
            }
        } else if dentro && !(atual.sql.is_empty() && (l.starts_with("use ") || l.starts_with("SET timestamp="))) {
            atual.sql.push_str(l);
            atual.sql.push('\n');
        }
    }
    fechar(&mut atual);
    let mut v: Vec<Consulta> = grupos.into_values().map(|(g, _)| g).collect();
    let (total, ms, paginas) = (v.iter().map(|g| g.vezes).sum(), v.iter().map(|g| g.ms).sum(), conexoes.len());
    v.sort_by(|a, b| b.ms.total_cmp(&a.ms).then_with(|| a.sql.cmp(&b.sql)));
    // as que pesam primeiro; a repetida e rápida entra mesmo fora das 60 mais demoradas
    let mut n = 0;
    v.retain(|g| {
        n += 1;
        n <= 60 || g.na_pagina >= 5
    });
    RaioX { total, ms, paginas, consultas: v }
}

// Volta a configuração, lê o arquivo e o apaga: ele tem os valores das consultas.
fn raiox_parar(c: &Cfg, logs: &Path) -> Result<RaioX, String> {
    let volta = RAIO_X_VOLTA.lock().unwrap_or_else(|e| e.into_inner()).take();
    // sem o anterior (o Elefante reabriu no meio), os padrões do MariaDB
    let volta = volta.unwrap_or_else(|| "SET GLOBAL slow_query_log=0; SET GLOBAL long_query_time=10; SET GLOBAL log_slow_filter=DEFAULT; SET GLOBAL slow_query_log_file=DEFAULT".into());
    sql(c, c.mysql_port, &volta)?;
    let arq = logs.join(RAIO_X);
    let f = fs::File::open(&arq).map_err(|_| "A gravação ficou vazia. Ligue de novo, abra a página do seu site e depois pare.".to_string())?;
    let r = analisar(BufReader::new(f));
    let _ = fs::remove_file(&arq);
    Ok(r)
}

#[tauri::command(async)]
pub fn db_raiox_estado(st: State<App>) -> Result<bool, String> {
    precisa_mariadb(&st)?;
    raiox_ligado(&cfg_banco(&st))
}

#[tauri::command(async)]
pub fn db_raiox_ligar(st: State<App>) -> Result<(), String> {
    precisa_mariadb(&st)?;
    let logs = st.home.join("logs");
    fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    raiox_ligar(&cfg_banco(&st), &logs)
}

#[tauri::command(async)]
pub fn db_raiox_parar(st: State<App>) -> Result<RaioX, String> {
    precisa_mariadb(&st)?;
    raiox_parar(&cfg_banco(&st), &st.home.join("logs"))
}

// HeidiSQL já conectado no MariaDB daqui, com o banco aberto: sem passar pela lista de sessões, onde ficam os servidores
// de fora.
#[tauri::command(async)]
pub fn db_heidi(st: State<App>, db: String) -> Result<(), String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    banco_existe(&c, &db)?;
    let exe = heidi_exe(&c)?;
    // raw_arg: ele só entende as aspas em volta do valor, e o args() as põe em volta do argumento inteiro
    let args = format!("--description=\"Elefante (este PC)\" --nettype=0 --host=127.0.0.1 --user=root --port={} --databases=\"{db}\"", c.mysql_port);
    if db.contains('"') {
        return Err(format!("O HeidiSQL não abre direto um banco com aspas no nome ({db}). Use Abrir HeidiSQL e escolha o banco nele."));
    }
    Command::new(exe).raw_arg(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---- ver as consultas (ficam ligadas até o MariaDB reiniciar: o registro de todas pesa) ----

fn sql_consultas(tipo: &str, ligar: bool, logs: &Path) -> Result<String, String> {
    let dir = fwd(logs).replace('\'', "''");
    match (tipo, ligar) {
        ("lentas", true) => Ok(format!("SET GLOBAL log_output='FILE'; SET GLOBAL slow_query_log_file='{dir}/mysql-lentas.log'; SET GLOBAL long_query_time=0.5; SET GLOBAL slow_query_log=1")),
        ("lentas", false) => Ok("SET GLOBAL slow_query_log=0".into()),
        ("todas", true) => Ok(format!("SET GLOBAL log_output='FILE'; SET GLOBAL general_log_file='{dir}/mysql-consultas.log'; SET GLOBAL general_log=1")),
        ("todas", false) => Ok("SET GLOBAL general_log=0".into()),
        _ => Err("Registro de consultas desconhecido.".into()),
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Consultas {
    lentas: bool,
    todas: bool,
}

fn ler_consultas(c: &Cfg) -> Result<Consultas, String> {
    let r = sql(c, c.mysql_port, "SELECT @@global.slow_query_log, @@global.general_log")?;
    let mut v = r.split_whitespace();
    // o raio-X usa o registro de lentas: enquanto ele grava, as lentas não estão indo para o log delas
    Ok(Consultas { lentas: v.next() == Some("1") && !raiox_ligado(c)?, todas: v.next() == Some("1") })
}

fn mudar_consultas(c: &Cfg, tipo: &str, ligar: bool, logs: &Path) -> Result<(), String> {
    let q = sql_consultas(tipo, ligar, logs)?;
    // mudar o registro no meio pararia a gravação em silêncio, e o arquivo dela, com os valores das consultas, ficaria
    if tipo == "lentas" && raiox_ligado(c)? {
        return Err("O raio-X está gravando e usa este mesmo registro. Pare a gravação em Bancos de dados e tente de novo.".into());
    }
    sql(c, c.mysql_port, &q).map(|_| ())
}

#[tauri::command(async)]
pub fn db_consultas_estado(st: State<App>) -> Result<Consultas, String> {
    precisa_mariadb(&st)?;
    ler_consultas(&cfg_banco(&st))
}

#[tauri::command(async)]
pub fn db_consultas(st: State<App>, tipo: String, ligar: bool) -> Result<(), String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    let logs = st.home.join("logs");
    fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    mudar_consultas(&c, &tipo, ligar, &logs)
}

// ---- importar ----

enum Cmd {
    Use(String),
    Banco, // CREATE / DROP / ALTER DATABASE (ou SCHEMA)
    Junto, // comando de banco grudado em outro na mesma linha (ex.: "USE loja; INSERT ...")
}

// Tira o que esconderia o comando no começo da linha: o BOM do Bloco de Notas e o `/*!50003` do mysqldump.
fn sem_condicional(s: &str) -> &str {
    let t = s.trim_start_matches('\u{feff}').trim();
    t.strip_prefix("/*!").map_or(t, |r| r.trim_start_matches(|ch: char| ch.is_ascii_digit()).trim_start())
}

// Diz quais linhas são o corpo de uma rotina (procedure, trigger...): do CREATE até o delimitador trocado pelo DELIMITER.
// Ali um `USE INDEX` no começo da linha é parte da consulta. Na dúvida a linha fica de fora, e o `filtrar` a confere.
struct Rotinas {
    delimitador: Vec<u8>,
    no_corpo: bool,
}

impl Rotinas {
    // A linha continua um corpo já aberto?
    fn continua(&mut self, linha: &[u8]) -> bool {
        let continua = self.no_corpo;
        let s = String::from_utf8_lossy(&linha[..linha.len().min(300)]);
        let t = sem_condicional(&s);
        let mut palavras = t.split_whitespace();
        let primeira = palavras.next().unwrap_or("").to_ascii_uppercase();
        if !continua && primeira == "DELIMITER" {
            self.delimitador = palavras.next().unwrap_or(";").into();
        } else if continua || primeira.starts_with("CREATE") {
            let fecha = linha.windows(self.delimitador.len()).any(|w| w == self.delimitador);
            self.no_corpo = self.delimitador != b";" && !fecha;
        }
        continua
    }
}

// Linha do .sql que escolhe, cria, muda ou apaga um banco: formato do mysqldump (`/*!40000 DROP DATABASE ...*/;`),
// do HeidiSQL e do phpMyAdmin. Olha só o começo: os INSERT gigantes do dump nunca começam com um desses comandos.
// O ALTER vem no backup de procedures e triggers (`ALTER DATABASE `loja` CHARACTER SET ... ;;`) e cita o banco original.
fn comando(linha: &[u8]) -> Option<Cmd> {
    let s = String::from_utf8_lossy(&linha[..linha.len().min(300)]);
    let t = sem_condicional(&s);
    let up = t.to_ascii_uppercase();
    let cmd = if ["CREATE DATABASE", "CREATE SCHEMA", "DROP DATABASE", "DROP SCHEMA", "ALTER DATABASE", "ALTER SCHEMA"].iter().any(|k| up.starts_with(k)) {
        Cmd::Banco
    } else if up.starts_with("USE") && t[3..].starts_with(|ch: char| ch == '`' || ch.is_whitespace()) {
        // USE `nome`; ou USE nome (o cliente mysql aceita sem ;). "USER_ID" e "use_cache" não contam.
        let resto = t[3..].trim_start();
        let nome = match resto.strip_prefix('`') {
            Some(r) => r.split('`').next(),
            None => resto.split(|ch: char| ch == ';' || ch.is_whitespace()).next(),
        }
        .filter(|n| !n.is_empty())?;
        Cmd::Use(nome.to_string())
    } else {
        return None;
    };
    // A linha inteira é pulada, então ela só pode ter esse comando (depois do ; só comentário).
    // ponytail: comando de banco grudado em outro é recusado; cortar só ele se isso aparecer em dump de verdade
    let depois = t.split_once(';').map_or("", |(_, d)| d.trim_start_matches(';').trim()); // ;; = DELIMITER do mysqldump
    let sozinho = linha.len() <= 300 && (depois.is_empty() || depois.starts_with("--") || depois.starts_with('#') || depois.starts_with("/*"));
    Some(if sozinho { cmd } else { Cmd::Junto })
}

// Copia o .sql pro mysql sem as linhas de `comando`: tudo cai no banco que veio na linha de comando.
// Err = o arquivo tem mais de um banco ou comando de banco grudado em outro (para antes de mandar a linha),
// ou a leitura parou no meio. `leu` recebe quantos bytes cada linha tinha (é o que dá o percentual).
fn filtrar(mut r: impl BufRead, w: &mut impl Write, mut leu: impl FnMut(u64)) -> Result<(), String> {
    let (mut linha, mut banco, mut num) = (Vec::new(), None::<String>, 0);
    let mut rotinas = Rotinas { delimitador: b";".to_vec(), no_corpo: false };
    loop {
        linha.clear();
        let lidos = r
            .read_until(b'\n', &mut linha)
            .map_err(|e| format!("A leitura do arquivo parou no meio ({e}). Confira se ele abre normalmente e importe de novo."))?;
        if lidos == 0 {
            break;
        }
        num += 1;
        leu(lidos as u64);
        let cmd = if rotinas.continua(&linha) { None } else { comando(&linha) };
        match cmd {
            Some(Cmd::Junto) => {
                return Err(format!(
                    "A linha {num} do arquivo junta um USE ou CREATE/DROP/ALTER DATABASE com outro comando. Deixe esse comando sozinho na linha e importe de novo (nada foi mantido)."
                ));
            }
            Some(Cmd::Use(nome)) => {
                if let Some(b) = banco.as_ref().filter(|b| **b != nome) {
                    return Err(format!(
                        "Esse arquivo tem mais de um banco ('{b}' e '{nome}'), e cada importação recebe um só. Gere um .sql por banco e importe um de cada vez (nada foi mantido)."
                    ));
                }
                banco = Some(nome);
            }
            Some(Cmd::Banco) => {}
            None => {
                if w.write_all(&linha).is_err() {
                    break; // o mysql parou de ler (erro no SQL): o motivo vem no stderr dele
                }
            }
        }
    }
    let _ = w.flush();
    Ok(())
}

// Roda o mysql com o .sql passando pelo `filtrar`. A thread escreve enquanto o wait_with_output lê o stderr:
// numa thread só, o stderr cheio travaria a escrita e as duas pontas ficariam esperando uma pela outra.
fn importar(c: &Cfg, db: &str, arquivo: fs::File, mut aviso: impl FnMut(u8) + Send + 'static) -> Result<(), String> {
    let mysql = bin(c, "mysql.exe");
    let usar = format!("USE `{}`;\n", db.replace('`', "``")); // pela entrada, como no `sql`: o nome pode ter acento
    let total = arquivo.metadata().map(|m| m.len()).unwrap_or(0).max(1);
    let mut ch = Command::new(&mysql)
        .args(conn(c.mysql_port))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| format!("{}: {e}", mysql.display()))?;
    let mut entrada = BufWriter::new(ch.stdin.take().unwrap()); // é piped
    let escritor = thread::spawn(move || {
        let (mut lidos, mut ultimo) = (0u64, 0u8);
        let _ = entrada.write_all(usar.as_bytes());
        filtrar(BufReader::new(arquivo), &mut entrada, |n| {
            lidos += n;
            let pct = (lidos * 100 / total).min(100) as u8;
            if pct != ultimo {
                ultimo = pct;
                aviso(pct);
            }
        })
    });
    let r = ch.wait_with_output().map_err(|e| e.to_string())?;
    // se o filtro parou no meio, o mysql termina "bem" (executou só o que recebeu): o filtro decide primeiro
    escritor.join().unwrap_or_else(|_| Err("A leitura do arquivo parou no meio. Importe de novo.".into()))?;
    if r.status.success() {
        Ok(())
    } else {
        Err(format!("Falha ao importar (nada foi mantido): {}", String::from_utf8_lossy(&r.stderr).trim()))
    }
}

// Importa um .sql para um banco NOVO (se já existir, recusa pra não misturar com dados atuais).
// As linhas USE / CREATE DATABASE / DROP DATABASE do arquivo são puladas: sem isso, um backup feito com
// --databases (como o do Elefante) trocava pro banco original no meio e sobrescrevia as tabelas dele.
fn importar_novo(c: &Cfg, p: &Path, db: &str, aviso: impl FnMut(u8) + Send + 'static) -> Result<(), String> {
    validar_novo(c, db)?;
    let arquivo = fs::File::open(p).map_err(|e| e.to_string())?; // antes do CREATE: falhar aqui não deixa banco vazio
    sql(c, c.mysql_port, &format!("CREATE DATABASE `{db}` CHARACTER SET utf8mb4"))?;
    importar(c, db, arquivo, aviso).inspect_err(|_| {
        // o banco foi criado agora há pouco (estava vazio): remove pra não deixar importação pela metade
        let _ = sql(c, c.mysql_port, &format!("DROP DATABASE `{db}`"));
    })
}

#[tauri::command(async)]
pub fn db_import_sql(app: AppHandle, st: State<App>, path: String, db: String) -> Result<String, String> {
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    let p = PathBuf::from(path.trim().trim_matches('"'));
    if !p.is_file() {
        return Err(format!("Arquivo não encontrado: {}", p.display()));
    }
    importar_novo(&c, &p, &db, aviso_de(&app))?;
    Ok(format!("'{}' importado para o banco '{db}'.", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()))
}

// (8, 4) a partir de "php-8.4.27-Win32-vs17-x64"
pub fn versao_numeros(s: &str) -> Option<(u32, u32)> {
    let m = maior_menor(s)?;
    let (a, b) = m.split_once('.')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

// "10.6.28-MariaDB" / "mariadb-10.6.28-winx64" -> "10.6"
pub fn maior_menor(s: &str) -> Option<String> {
    let ini = s.find(|ch: char| ch.is_ascii_digit())?;
    let mut p = s[ini..].split(|ch: char| !ch.is_ascii_digit() && ch != '.').next()?.split('.');
    Some(format!("{}.{}", p.next()?, p.next()?))
}

fn copiar_pasta(de: &Path, para: &Path) -> Result<(), String> {
    let s = Command::new("robocopy")
        .arg(de)
        .arg(para)
        .args(["/E", "/R:1", "/W:1", "/NFL", "/NDL", "/NP", "/NJH", "/NJS"])
        .creation_flags(NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if s.code().unwrap_or(99) < 8 { Ok(()) } else { Err(format!("Falha ao copiar {} (robocopy {:?}).", de.display(), s.code())) }
}

fn porta_livre() -> Result<u16, String> {
    (13999u16..14100).find(|&p| !in_use(p)).ok_or_else(|| "Sem porta livre pro servidor temporário.".to_string())
}

// Abre uma pasta de dados antiga do MariaDB (mesma versão) num servidor temporário SOBRE UMA CÓPIA e traz os bancos
// pro MariaDB do Elefante. Bancos que já existem aqui são pulados. Usuários e senhas não são importados.
#[tauri::command(async)]
pub fn db_import_legacy(st: State<App>, path: String) -> Result<String, String> {
    // a limpeza de temporários apagaria a cópia. Antes de tudo: a espera pode ser longa, e o MariaDB mudar nela
    let _t = components::BAIXANDO.lock().unwrap_or_else(|e| e.into_inner());
    precisa_mariadb(&st)?;
    let c = cfg_banco(&st);
    let origem = PathBuf::from(path.trim().trim_matches('"'));
    if !origem.join("mysql").is_dir() || !origem.join("ibdata1").exists() {
        return Err("Essa não parece uma pasta de dados do MariaDB (faltam as pastas 'mysql' e o arquivo ibdata1).".into());
    }
    // a versão da pasta precisa bater com a do servidor que vai abri-la
    let da_pasta = fs::read_to_string(origem.join("mysql_upgrade_info")).ok().and_then(|t| maior_menor(t.trim()));
    let do_servidor = maior_menor(&c.mysql);
    if let (Some(a), Some(b)) = (&da_pasta, &do_servidor) {
        if a != b {
            return Err(format!("Essa pasta é do MariaDB {a}, mas o Elefante usa o {b}. Dá pra abrir só com o mesmo número de versão."));
        }
    }
    let ja_existem = user_dbs(&c, c.mysql_port)?;
    let tmp = st.home.join("tmp").join(format!("legacy-{}", extras::stamp()));
    let dados = tmp.join("dados");
    let dumps = tmp.join("dumps");
    fs::create_dir_all(&dumps).map_err(|e| e.to_string())?;
    copiar_pasta(&origem, &dados)?;

    let porta = porta_livre()?;
    let log = tmp.join("mysqld.log");
    let base = Path::new(&c.bin).join("mysql").join(&c.mysql);
    let mut srv = Command::new(bin(&c, "mysqld.exe"));
    srv.args([
        "--no-defaults".into(),
        format!("--basedir={}", fwd(&base)),
        format!("--datadir={}", fwd(&dados)),
        format!("--port={porta}"),
        "--bind-address=127.0.0.1".into(),
        "--skip-grant-tables".into(), // servidor temporário só local: evita depender das senhas da instalação antiga
        "--skip-name-resolve".into(),
        "--max-allowed-packet=1G".into(),
        "--console".into(),
    ]);
    let f = fs::File::create(&log).map_err(|e| e.to_string())?;
    srv.creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(f.try_clone().map_err(|e| e.to_string())?).stderr(f);
    let mut filho = srv.spawn().map_err(|e| format!("mysqld temporário: {e}"))?;
    jobs::adotar(&filho);

    let resultado = (|| -> Result<String, String> {
        // espera o servidor temporário ficar pronto
        let mut pronto = false;
        for _ in 0..120 {
            if let Ok(Some(_)) = filho.try_wait() {
                return Err(erro_servidor_temporario(&log, &c));
            }
            if TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], porta)), Duration::from_millis(300)).is_ok() {
                pronto = true;
                break;
            }
            thread::sleep(Duration::from_millis(500));
        }
        if !pronto {
            return Err(format!("O servidor temporário demorou demais pra subir:\n{}", tail(&log)));
        }
        let bancos = user_dbs(&c, porta)?;
        if bancos.is_empty() {
            return Err("Não encontrei nenhum banco seu nessa pasta (só os do sistema).".into());
        }
        let (mut ok, mut pulados) = (Vec::new(), Vec::new());
        for (i, d) in bancos.iter().enumerate() {
            if ja_existem.contains(d) {
                pulados.push(d.clone());
                continue;
            }
            let arq = dumps.join(format!("{i}-{}.sql", nome_arquivo(d)));
            dump_um(&Cfg { mysql_port: porta, ..c.clone() }, d, &arq).map_err(|e| format!("Falha ao ler '{d}': {e}"))?;
            let r = Command::new(bin(&c, "mysql.exe"))
                .args(conn(c.mysql_port))
                .stdin(Stdio::from(fs::File::open(&arq).map_err(|e| e.to_string())?))
                .creation_flags(NO_WINDOW)
                .output()
                .map_err(|e| e.to_string())?;
            if !r.status.success() {
                // o banco não existia antes desta importação: remove o que ficou pela metade
                let _ = sql(&c, c.mysql_port, &format!("DROP DATABASE IF EXISTS `{}`", d.replace('`', "``")));
                return Err(format!("Falha ao importar '{d}' (removido; nada ficou pela metade): {}", String::from_utf8_lossy(&r.stderr).trim()));
            }
            ok.push(d.clone());
        }
        Ok(format!(
            "{}{}",
            if ok.is_empty() { "Nenhum banco novo pra importar.".to_string() } else { format!("Importados {}: {}.", ok.len(), ok.join(", ")) },
            if pulados.is_empty() { String::new() } else { format!(" Pulados (já existiam): {}.", pulados.join(", ")) }
        ))
    })();

    // desliga o servidor temporário e apaga só a pasta temporária
    let _ = out(&bin(&c, "mysqladmin.exe"), &[format!("--port={porta}"), "--user=root".into(), "--host=127.0.0.1".into(), "shutdown".into()]);
    for _ in 0..50 {
        if let Ok(Some(_)) = filho.try_wait() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    jobs::encerrar(&mut filho);
    if tmp.starts_with(st.home.join("tmp")) {
        let _ = fs::remove_dir_all(&tmp);
    }
    resultado
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versao_maior_menor() {
        assert_eq!(maior_menor("10.6.28-MariaDB").as_deref(), Some("10.6"));
        assert_eq!(maior_menor("mariadb-11.2.5-winx64").as_deref(), Some("11.2"));
        assert_eq!(maior_menor("sem numero"), None);
    }

    #[test]
    fn nomes_de_banco() {
        assert!(nome_ok("meu_api"));
        assert!(!nome_ok("meu-api"));
        assert!(!nome_ok("a b"));
        assert!(!nome_ok(""));
        assert_eq!(nome_arquivo("meu_api"), "meu_api");
        let nomes = ["loja-nova", "loja_nova", "loja nova", "ação", "acao", "a/b", "a%2Fb", "a:b"].map(nome_arquivo);
        assert_eq!(nomes, ["loja-nova", "loja_nova", "loja nova", "ação", "acao", "a%2Fb", "a%252Fb", "a%3Ab"], "um arquivo por banco");
    }

    // Backup do Elefante (mysqldump --databases, CRLF): só saem as linhas que trocam, criam ou apagam banco.
    #[test]
    fn import_pula_so_as_linhas_de_banco() {
        let fica = "/*!40101 SET NAMES utf8mb4 */;\r\nCREATE TABLE `users` (\r\n  USER_ID INT,\r\n  use_cache INT);\r\n\
                    -- USE outro\r\nINSERT INTO `users` VALUES (1,'USE outro;');\r\n";
        let dump = format!(
            "/*!40000 DROP DATABASE IF EXISTS `meudb`*/;\r\nCREATE DATABASE /*!32312 IF NOT EXISTS*/ `meudb` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;\r\n\
             USE `meudb`;\r\n{fica}use meudb\r\n"
        );
        let mut saida = Vec::new();
        filtrar(dump.as_bytes(), &mut saida, |_| {}).unwrap();
        assert_eq!(String::from_utf8(saida).unwrap(), fica, "o 2º USE do mesmo banco também sai, sem erro");
    }

    // mysqldump com procedure: o ALTER cita o banco original e vem dentro de DELIMITER ;;
    #[test]
    fn import_pula_o_alter_do_banco_original() {
        let dump = "DELIMITER ;;\nALTER DATABASE `loja` CHARACTER SET latin1 COLLATE latin1_swedish_ci ;;\nCREATE PROCEDURE p() SELECT 1 ;;\nDELIMITER ;\nALTER TABLE t ADD c INT;\n";
        let mut saida = Vec::new();
        filtrar(dump.as_bytes(), &mut saida, |_| {}).unwrap();
        assert_eq!(String::from_utf8(saida).unwrap(), "DELIMITER ;;\nCREATE PROCEDURE p() SELECT 1 ;;\nDELIMITER ;\nALTER TABLE t ADD c INT;\n");
    }

    // Numa rotina, a linha pode começar com USE INDEX ou DROP DATABASE: é o corpo dela, e não troca de banco.
    #[test]
    fn import_mantem_o_corpo_da_rotina() {
        let corpo = "DELIMITER ;;\n/*!50003 CREATE*/ /*!50017 DEFINER=`root`@`localhost`*/ /*!50003 TRIGGER g BEFORE INSERT ON t FOR EACH ROW BEGIN\n\
                     \x20 SELECT id INTO @x FROM t\n  USE INDEX (ix)\n  WHERE id = 1; SELECT 2;\n  use index (a); SELECT 3;\nEND */;;\nDELIMITER ;\n\
                     DELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\nDROP DATABASE velho;\nEND\n$$\nDELIMITER ;\n";
        let mut saida = Vec::new();
        filtrar(format!("USE `loja`;\n{corpo}").as_bytes(), &mut saida, |_| {}).unwrap();
        assert_eq!(String::from_utf8(saida).unwrap(), corpo);
    }

    // Fora do corpo, o USE continua barrado, com qualquer delimitador.
    #[test]
    fn import_recusa_o_segundo_banco_entre_as_rotinas() {
        for antes in ["", "/* rotinas */\n", "CREATE PROCEDURE p()\nSELECT 1 $$\n", "CREATE PROCEDURE p() SELECT 1 $$ -- fim\n", "CREATE PROCEDURE p()\nBEGIN\nDELIMITER x\nEND\n$$\n"] {
            let e = filtrar(format!("USE loja;\nDELIMITER $$\n{antes}USE blog $$\n").as_bytes(), &mut Vec::new(), |_| {}).unwrap_err();
            assert!(e.contains("'loja' e 'blog'"), "{antes}: {e}");
        }
    }

    #[test]
    fn import_conta_os_bytes_lidos() {
        let dump = "USE loja;\nx;\n";
        let mut total = 0;
        filtrar(dump.as_bytes(), &mut Vec::new(), |n| total += n).unwrap();
        assert_eq!(total, dump.len() as u64, "linha pulada também conta: o percentual chega a 100");
    }

    #[test]
    fn import_para_antes_do_segundo_banco() {
        let mut saida = Vec::new();
        let e = filtrar("USE `loja`;\nINSERT INTO p VALUES (1);\nUSE blog;\nINSERT INTO q VALUES (2);\n".as_bytes(), &mut saida, |_| {}).unwrap_err();
        assert!(e.contains("'loja' e 'blog'"), "{e}");
        assert_eq!(saida, b"INSERT INTO p VALUES (1);\n", "nada do 2º banco é mandado");
    }

    // Pular a linha toda perderia o INSERT; e linha longa passaria inteira, com o USE trocando de banco.
    #[test]
    fn import_recusa_use_grudado_em_outro_comando() {
        let longa = format!("USE loja; INSERT INTO t VALUES ('{}');\n", "a".repeat(400));
        for dump in ["x;\nUSE loja; INSERT INTO t VALUES (1);\n", &format!("x;\n{longa}"), "x;\n\u{feff}USE loja; DROP TABLE t;\n"] {
            let mut saida = Vec::new();
            let e = filtrar(dump.as_bytes(), &mut saida, |_| {}).unwrap_err();
            assert!(e.contains("linha 2"), "{e}");
            assert_eq!(saida, b"x;\n", "a linha grudada não é mandada");
        }
        let mut saida = Vec::new();
        filtrar("USE loja; -- banco da loja\nx;\n".as_bytes(), &mut saida, |_| {}).unwrap();
        assert_eq!(saida, b"x;\n", "comentário depois do ; pode");
    }

    fn pasta_de_teste(nome: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("elefante-teste-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn limpeza_so_mexe_nos_automaticos_mais_antigos() {
        let p = pasta_de_teste("limpeza");
        for n in ["auto-20260101-000000", "auto-20260102-000000", "auto-20260103-000000", "db-20250101-000000", "antes-de-apagar-loja-20250101-000000", "outra-coisa"] {
            fs::create_dir_all(p.join(n)).unwrap();
        }
        limpar_automaticos(&p, 2, &[]);
        assert!(!p.join("auto-20260101-000000").exists(), "o mais antigo sai");
        for n in ["auto-20260102-000000", "auto-20260103-000000", "db-20250101-000000", "antes-de-apagar-loja-20250101-000000", "outra-coisa"] {
            assert!(p.join(n).exists(), "{n} fica");
        }
        limpar_automaticos(&p, 5, &[]);
        assert!(p.join("auto-20260102-000000").exists(), "menos que o limite: nada sai");
        let _ = fs::remove_dir_all(&p);
    }

    #[test]
    fn limpeza_guarda_a_ultima_copia_de_um_banco_que_vem_falhando() {
        let p = pasta_de_teste("ultima-copia");
        let poe = |pasta: &str, arq: &str, banco: &str| {
            fs::create_dir_all(p.join(pasta)).unwrap();
            fs::write(p.join(pasta).join(arq), format!("-- MariaDB dump\n\nCREATE DATABASE `{banco}`;\n\nUSE `{banco}`;\n")).unwrap();
        };
        for (d, com_ela) in [("auto-20260101-000000", true), ("auto-20260102-000000", true), ("auto-20260103-000000", false), ("auto-20260104-000000", false)] {
            poe(d, "blog.sql", "blog");
            if com_ela {
                poe(d, "loja_nova.sql", "loja-nova"); // nome de arquivo dos backups antigos
            }
        }
        limpar_automaticos(&p, 1, &["blog".to_string(), "loja-nova".into(), "nunca_salvo".into()]);
        let ficou: Vec<String> = automaticos(&p).iter().map(|f| f.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(ficou, ["auto-20260102-000000", "auto-20260104-000000"]);
        let _ = fs::remove_dir_all(&p);
    }

    #[test]
    fn automatico_roda_sem_nenhum_ou_com_o_ultimo_velho() {
        let p = pasta_de_teste("precisa");
        assert!(precisa_automatico(&p), "nenhum ainda");
        assert!(precisa_automatico(&p.join("pasta-que-nao-existe")));
        fs::create_dir_all(p.join("db-20990101-000000")).unwrap();
        assert!(precisa_automatico(&p), "backup manual não conta");
        fs::create_dir_all(p.join("auto-20260101-000000")).unwrap();
        assert!(!precisa_automatico(&p), "a pasta acabou de ser criada: menos de 24 h");
        let _ = fs::remove_dir_all(&p);
    }

    #[test]
    fn lista_de_backups_mais_novo_primeiro_e_sem_os_parciais() {
        let p = pasta_de_teste("lista");
        for (d, a) in [("auto-20261108-140230", "loja"), ("db-20261109-090000", "blog"), ("antes-de-apagar-x-20261001-120000", "x"), (".parcial-auto-20261110-000000", "z"), ("outra", "y")] {
            fs::create_dir_all(p.join(d)).unwrap();
            fs::write(p.join(d).join(format!("{a}.sql")), vec![0u8; 2_097_152]).unwrap();
        }
        let l = ler_backups(&p);
        assert_eq!(l.iter().map(|b| b.tipo).collect::<Vec<_>>(), ["manual", "automatico", "antes-de-apagar"]);
        assert_eq!(l[1].quando, "08/11/2026 14:02");
        assert_eq!((l[1].mb, l[1].arquivos[0].banco.as_str(), l[1].arquivos[0].mb), (2.0, "loja", 2.0));
        assert!(l[1].arquivos[0].caminho.ends_with("auto-20261108-140230\\loja.sql"));
        assert!(ler_backups(&p.join("nao-existe")).is_empty());
        let _ = fs::remove_dir_all(&p);
    }

    #[test]
    fn tabela_lida_do_show_create() {
        let t = ler_tabela(&sem_escape(r"CREATE TABLE `t` (\n  `id` int(11) NOT NULL AUTO_INCREMENT,\n  `a``b` varchar(10) DEFAULT 'x,\\'y' COMMENT 'KEY `z`',\n  PRIMARY KEY (`id`),\n  UNIQUE KEY `u` (`a``b`),\n  KEY `k` (`id`,`a``b`),\n  CONSTRAINT `fk` FOREIGN KEY (`id`) REFERENCES `p` (`id`) ON DELETE CASCADE,\n  CONSTRAINT `ck` CHECK (`id` > 0)\n) ENGINE=InnoDB AUTO_INCREMENT=57 DEFAULT CHARSET=latin1"));
        assert_eq!(t.colunas.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), ["`id`", "`a``b`"]);
        assert_eq!(t.colunas[1].1, r"varchar(10) DEFAULT 'x,\'y' COMMENT 'KEY `z`'");
        assert_eq!(t.chaves.keys().map(String::as_str).collect::<Vec<_>>(), ["CONSTRAINT `ck`", "FOREIGN KEY `fk`", "KEY `k`", "KEY `u`", "PRIMARY KEY"]);
        assert_eq!(t.opcoes, "ENGINE=InnoDB DEFAULT CHARSET=latin1", "o contador não é estrutura");
        assert!(t.criar.ends_with("\n) ENGINE=InnoDB DEFAULT CHARSET=latin1") && !t.criar.contains("AUTO_INCREMENT="));
    }

    #[test]
    fn troca_de_tipo_que_pode_cortar_leva_aviso() {
        for (de, para, corta) in [
            ("decimal(10,4) DEFAULT NULL", "decimal(10,2) DEFAULT NULL", true),
            ("decimal(10,2)", "decimal(10,4)", true),
            ("datetime NOT NULL", "date NOT NULL", true),
            ("varchar(80)", "varchar(20)", true),
            ("int(11)", "int(11) unsigned", true),
            ("enum('a','b c') NOT NULL", "enum('a') NOT NULL", true),
            ("varchar(20) DEFAULT 'x'", "varchar(80) NOT NULL", false),
            ("enum('a','b c') NOT NULL", "enum('a','b c') DEFAULT NULL", false),
        ] {
            assert_eq!(pode_cortar(de, para), corta, "{de} -> {para}");
        }
        let t = |def: &str| BTreeMap::from([("t".to_string(), ler_tabela(&format!("CREATE TABLE `t` (\n  `valor` {def}\n) ENGINE=InnoDB")))]);
        let v = diferenca(&t("decimal(10,2)"), &t("decimal(10,4)"));
        assert_eq!(v, ["ALTER TABLE `t`\n  -- ATENÇÃO: `valor` passa de decimal(10,4) para decimal(10,2). O que não couber pode ser cortado: faça um backup antes.\n  MODIFY COLUMN `valor` decimal(10,2);"]);
        assert_eq!(diferenca(&t("varchar(80)"), &t("varchar(20)")), ["ALTER TABLE `t`\n  MODIFY COLUMN `valor` varchar(80);"]);
    }

    #[test]
    fn nome_com_quebra_de_linha_nao_sai_do_comentario() {
        let t = |sql: &str| ler_tabela(sql);
        let modelo = BTreeMap::from([("t".to_string(), t("CREATE TABLE `t` (\n  `id` int\n) ENGINE=InnoDB"))]);
        let mut a = t("CREATE TABLE `t` (\n  `id` int\n) ENGINE=InnoDB");
        a.colunas.push(("`x\nDROP DATABASE c;`".into(), "int".into()));
        a.chaves.insert("KEY `k\r\nDROP DATABASE k;`".into(), String::new());
        let alvo = BTreeMap::from([("t".to_string(), a), ("y\nDROP DATABASE t;".to_string(), t("CREATE TABLE `y` (\n  `id` int\n) ENGINE=InnoDB"))]);
        let v = diferenca(&modelo, &alvo);
        assert_eq!(v.len(), 3, "{v:?}");
        assert!(v.iter().all(|l| l.starts_with("-- ") && !l.contains(['\n', '\r'])), "{v:?}");
    }

    #[test]
    fn consulta_igual_com_outro_valor_e_o_mesmo_grupo() {
        for (q, s) in [
            ("select * from `veiculo2` where id = 10 limit 1;", "select * from `veiculo2` where id = ? limit ?"),
            ("select *\n  from t1 where nome = 'O''Brien \\' x' and v = -3.5", "select * from t1 where nome = ? and v = ?"),
            ("select * from t where id in (1, 2,3 , 4)", "select * from t where id in (?)"),
            ("insert into t (a,b) values (1,'x'), (2,\"y\")", "insert into t (a,b) values (?)"),
            ("select /* id 7 */ a from t where h = 0xFF", "select a from t where h = ?"),
        ] {
            assert_eq!(sem_valores(q), s);
        }
        assert!(sem_valores("select 'sem fim").ends_with('?') && sem_valores("select `sem fim").ends_with("fim"));
    }

    #[test]
    fn raiox_agrupa_por_consulta_e_por_pagina() {
        let item = |con: u32, seg: &str, lidas: u32, q: &str| format!("# User@Host: root[root] @  [127.0.0.1]\n# Thread_id: {con}  Schema: loja  QC_hit: No\n# Query_time: {seg}  Lock_time: 0.000010  Rows_sent: 1  Rows_examined: {lidas}\n# Rows_affected: 0  Bytes_sent: 60\nuse loja;\nSET timestamp=1798000000;\n{q};\n");
        let mut log = String::from("mysqld, Version: 10.6 started with:\nTCP Port: 3306\nTime\t\t    Id Command\tArgument\n# Time: 261223 14:00:00\n");
        for i in 0..6 {
            log += &item(7, "0.001000", 1, &format!("select * from cliente\nwhere id = {i}"));
        }
        log += &item(8, "0.002000", 1, "select * from cliente where id = 9");
        log += &item(8, "0.500000", 90000, "select * from pedido where obs = 'a'");
        log += &item(8, "0.100000", 0, "SET NAMES utf8mb4");
        log += &item(9, "0.100000", 0, "SELECT @@global.x");
        log += "# User@Host: root[root] @  [127.0.0.1]\n# Thread_id: 8  Schema: loja  QC_hit: No\n# Query_time: 0.1  Lock_time: 0  Rows_sent: 0  Rows_examined: 0\n# administrator command: Quit;\n";
        let r = analisar(log.as_bytes());
        assert_eq!((r.total, r.paginas, r.consultas.len(), r.ms.round()), (8, 2, 2, 508.0), "{:?}", r.consultas);
        let (p, c) = (&r.consultas[0], &r.consultas[1]);
        assert_eq!((p.sql.as_str(), p.lidas, p.devolvidas), ("select * from pedido where obs = ?", 90000, 1));
        assert_eq!((c.vezes, c.na_pagina, c.pior_ms), (7, 6, 2.0));
    }

    // MariaDB de verdade num servidor descartável (pasta de dados nova no %TEMP%, porta livre), com o MariaDB do
    // Cfg padrão. Ao sair (mesmo com assert falhando), encerra o servidor e apaga a pasta.
    struct Descartavel {
        c: Cfg,
        srv: Child,
        tmp: PathBuf,
    }

    impl Drop for Descartavel {
        fn drop(&mut self) {
            jobs::encerrar(&mut self.srv);
            let _ = fs::remove_dir_all(&self.tmp);
        }
    }

    fn descartavel(nome: &str) -> Descartavel {
        let tmp = pasta_de_teste(nome); // o mysql_install_db só cria a última pasta
        let porta = porta_livre().unwrap();
        let c = Cfg { mysql_port: porta, backups: fwd(&tmp.join("backups")), ..Cfg::default() };
        let base = Path::new(&c.bin).join("mysql").join(&c.mysql);
        assert!(base.join("bin/mysqld.exe").exists(), "precisa do MariaDB em {}", fwd(&base));
        let dados = tmp.join("dados");
        let r = Command::new(bin(&c, "mysql_install_db.exe")).arg(format!("--datadir={}", fwd(&dados))).creation_flags(NO_WINDOW).output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let mut srv = Command::new(bin(&c, "mysqld.exe"))
            .args(["--no-defaults".into(), format!("--basedir={}", fwd(&base)), format!("--datadir={}", fwd(&dados)), format!("--port={porta}"), "--bind-address=127.0.0.1".into(), "--skip-name-resolve".into()])
            .creation_flags(NO_WINDOW)
            .spawn()
            .unwrap();
        jobs::adotar(&srv); // se o teste morrer no meio, o servidor morre junto
        while !porta_aberta(porta) {
            assert!(srv.try_wait().unwrap().is_none(), "o MariaDB descartável não subiu");
            thread::sleep(Duration::from_millis(300));
        }
        let d = Descartavel { c, srv, tmp };
        conferir_pasta(&d.c, &d.tmp);
        sql(&d.c, porta, "DROP DATABASE IF EXISTS test").unwrap(); // vem vazio na instalação do MariaDB
        d
    }

    // Antes de gravar num servidor de teste: a porta escolhida pode ter ido para outro MariaDB.
    fn conferir_pasta(c: &Cfg, pasta: &Path) {
        let dados = sql(c, c.mysql_port, "SELECT @@datadir").unwrap();
        assert!(dados.contains(&*pasta.file_name().unwrap().to_string_lossy()), "a porta respondeu por outro MariaDB: {dados}");
    }

    // O backup importado com outro nome vai pro banco novo e o original fica como estava.
    #[test]
    #[ignore = "sobe um MariaDB descartável: rode `cargo test import_real -- --ignored`"]
    fn import_real_nao_mexe_no_banco_original() {
        let d = descartavel("import");
        let (c, backup) = (&d.c, d.tmp.join("meudb.sql"));
        let q = |s: &str| sql(c, c.mysql_port, s).unwrap();
        q("CREATE DATABASE meudb; CREATE TABLE meudb.t (id INT); INSERT INTO meudb.t VALUES (1)");
        dump_um(c, "meudb", &backup).unwrap(); // o --databases põe `USE meudb` no arquivo
        q("INSERT INTO meudb.t VALUES (2)"); // trabalho feito depois do backup

        importar_novo(c, &backup, "meudb_segunda", |_| {}).unwrap();
        assert_eq!(q("SELECT GROUP_CONCAT(id ORDER BY id) FROM meudb.t").trim(), "1,2", "o original fica com o que mudou depois do backup");
        assert_eq!(q("SELECT GROUP_CONCAT(id) FROM meudb_segunda.t").trim(), "1", "o backup foi pro banco novo");
        assert!(importar_novo(c, &backup, "meudb", |_| {}).unwrap_err().contains("Já existe"), "nunca importa por cima de um banco");
        assert_eq!(q("SELECT GROUP_CONCAT(id ORDER BY id) FROM meudb.t").trim(), "1,2");
    }

    // Voltar apaga o banco antes de importar: uma rotina com USE INDEX no começo da linha tem que entrar.
    #[test]
    #[ignore = "sobe um MariaDB descartável: rode `cargo test import_real -- --ignored`"]
    fn import_real_volta_banco_com_use_index_na_rotina() {
        let d = descartavel("use-index");
        let (c, backup) = (&d.c, d.tmp.join("loja.sql"));
        let q = |s: &str| sql(c, c.mysql_port, s).unwrap();
        q("CREATE DATABASE loja; CREATE TABLE loja.t (id INT, KEY ix (id)); INSERT INTO loja.t VALUES (1)");
        q("CREATE PROCEDURE loja.p() SELECT id FROM loja.t\nUSE INDEX (ix)\nWHERE id = 1");
        dump_um(c, "loja", &backup).unwrap();
        assert!(fs::read_to_string(&backup).unwrap().lines().any(|l| l.starts_with("USE INDEX")), "o backup guarda a quebra de linha");
        q("INSERT INTO loja.t VALUES (2)");

        voltar(c, &servidor(c).unwrap(), "loja", &backup, |_| {}).unwrap();
        assert_eq!(q("SELECT GROUP_CONCAT(id) FROM loja.t").trim(), "1");
        assert_eq!(q("CALL loja.p()").trim(), "1", "a rotina voltou inteira");
    }

    // Porta trocada nos Ajustes com o MariaDB no ar, e outro servidor na porta nova: as telas, o backup e o Parar seguem
    // no do Elefante.
    #[test]
    #[ignore = "sobe dois MariaDB descartáveis: rode `cargo test servico_real -- --ignored`"]
    fn servico_real_mariadb_segue_na_porta_em_que_subiu() {
        let h = pasta_de_teste("porta-trocada");
        let outro = descartavel("outro-servidor");
        let porta = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let c = Cfg { mysql_port: porta, backups: fwd(&h.join("backups")), ..Cfg::default() };
        save_cfg(&h, &c).unwrap();
        let a = App::new(h.clone());
        let raiox = h.join("logs").join(RAIO_X);
        fs::create_dir_all(h.join("logs")).unwrap();
        fs::write(&raiox, "sobrou de uma queda").unwrap();
        do_start(&a, "mysql").unwrap();
        assert!(!raiox.exists());
        conferir_pasta(&c, &h);
        sql(&c, porta, "CREATE DATABASE do_elefante; CREATE DATABASE loja; CREATE DATABASE IF NOT EXISTS test").unwrap();
        sql(&outro.c, outro.c.mysql_port, "CREATE DATABASE de_outro; CREATE DATABASE loja").unwrap();

        save_cfg(&h, &Cfg { mysql_port: outro.c.mysql_port, ..c }).unwrap();
        let c = cfg_banco(&a);
        assert_eq!(user_dbs(&c, c.mysql_port).unwrap(), ["do_elefante", "loja", "test"]);
        let da_lista = servidor(&c).unwrap();
        backup_automatico(&c).unwrap();
        let salvos: Vec<String> = ler_backups(&h.join("backups")).into_iter().flat_map(|b| b.arquivos).map(|x| x.banco).collect();
        assert_eq!(salvos, ["do_elefante", "loja", "test"]);

        raiox_ligar(&c, &h.join("logs")).unwrap();
        assert!(raiox.exists());
        do_stop(&a, "mysql");
        assert!(!raiox.exists(), "parado no meio da gravação: o arquivo tem os valores das consultas");
        let log = fs::read_to_string(h.join("logs/mysql.out")).unwrap();
        assert!(log.contains("Shutdown complete"), "encerrado à força:\n{log}");
        let c = cfg_banco(&a);
        assert_eq!(c.mysql_port, outro.c.mysql_port, "sem um do Elefante no ar, vale a porta salva");
        let r = apagar_com_backup(&c, &da_lista, "loja"); // confirmação aberta antes de ele parar
        let no_backup = apagar(&c, &da_lista, "loja"); // ele parou durante o backup
        assert_eq!(user_dbs(&outro.c, outro.c.mysql_port).unwrap(), ["de_outro", "loja"], "o banco do outro servidor fica");
        assert!(r.unwrap_err().contains("outro MariaDB"));
        assert!(no_backup.unwrap_err().contains("outro MariaDB"));
        let _ = fs::remove_dir_all(&h);
    }

    // O SQL gerado roda e deixa os dois iguais; o que só existe no alvo fica comentado.
    #[test]
    #[ignore = "sobe um MariaDB descartável: rode `cargo test bancos_real -- --ignored`"]
    fn bancos_real_compara_volta_e_tira_raiox() {
        let d = descartavel("comparar");
        let c = &d.c;
        let q = |s: &str| sql(c, c.mysql_port, s).unwrap();
        q("CREATE DATABASE novo; USE novo; CREATE TABLE pai (id INT PRIMARY KEY, uf CHAR(2)) COMMENT 'dos; dados';\
           CREATE TABLE a_filho (id INT NOT NULL AUTO_INCREMENT, pai_id INT, nome VARCHAR(80) NOT NULL DEFAULT 'it''s', extra TEXT, PRIMARY KEY (id), KEY k (nome,pai_id), CONSTRAINT fk FOREIGN KEY (pai_id) REFERENCES pai (id) ON DELETE CASCADE);\
           CREATE TABLE `só nova` (x INT); CREATE VIEW v AS SELECT id FROM pai; INSERT INTO pai VALUES (1,'SC'); INSERT INTO a_filho (pai_id) VALUES (1),(1)");
        q("CREATE DATABASE velho CHARACTER SET latin1; USE velho; CREATE TABLE pai (id INT PRIMARY KEY, uf CHAR(2), sobra INT);\
           CREATE TABLE a_filho (id INT NOT NULL, nome VARCHAR(20), pai_id INT, KEY k (nome), KEY fk (pai_id), CONSTRAINT fk FOREIGN KEY (pai_id) REFERENCES pai (id));\
           CREATE TABLE so_velha (x INT); INSERT INTO pai VALUES (1,'RS',5); INSERT INTO a_filho VALUES (7,'ana',1)");
        q("CREATE DATABASE vazio");
        let dif = |m: &str, a: &str| diferenca(&estrutura(c, m).unwrap(), &estrutura(c, a).unwrap());
        for alvo in ["velho", "vazio"] {
            let v = dif("novo", alvo);
            sql(c, c.mysql_port, &format!("USE {alvo}; SET FOREIGN_KEY_CHECKS=0; {}", v.join("\n"))).unwrap_or_else(|e| panic!("{e}\n{}", v.join("\n")));
            let resta = dif("novo", alvo);
            assert!(resta.iter().all(|s| s.starts_with("--")), "{alvo}: {resta:#?}");
            assert_eq!(resta.len(), if alvo == "velho" { 2 } else { 0 }, "{resta:#?}");
        }
        assert!(dif("novo", "novo").is_empty());
        q("CREATE DATABASE menor; CREATE TABLE menor.v (a DECIMAL(10,2), b DATE); CREATE DATABASE maior; CREATE TABLE maior.v (a DECIMAL(10,4), b DATETIME)");
        let v = dif("menor", "maior");
        assert_eq!(v[0].matches("-- ATENÇÃO").count(), 2, "{v:?}");
        q(&format!("USE maior; {}", v.join("\n")));
        assert!(dif("menor", "maior").is_empty(), "o SQL com os avisos roda");
        assert_eq!(q("SELECT nome, pai_id FROM velho.a_filho").trim(), "ana\t1", "os dados do alvo ficam");
        assert_eq!(q("SELECT sobra FROM velho.pai").trim(), "5", "a coluna que sobrou não foi apagada");

        // voltar: o banco fica como no backup, com o charset dele, e o de antes fica salvo
        let ponto = d.tmp.join("velho.sql");
        dump_um(c, "velho", &ponto).unwrap();
        q("DROP TABLE velho.a_filho; UPDATE velho.pai SET uf='PR'; CREATE TABLE velho.depois (x INT)");
        let daqui = servidor(c).unwrap();
        assert!(voltar(c, "outro", "velho", &ponto, |_| {}).unwrap_err().contains("outro MariaDB"));
        let salvo = voltar(c, &daqui, "velho", &ponto, |_| {}).unwrap();
        assert_eq!(q("SELECT uf FROM velho.pai").trim(), "RS");
        assert_eq!(q("SHOW TABLES FROM velho LIKE 'depois'").trim(), "");
        assert!(q("SHOW CREATE DATABASE velho").contains("latin1"));
        assert!(fs::read_to_string(salvo.join("velho.sql")).unwrap().contains("depois"));
        assert_eq!(ler_backups(Path::new(&c.backups))[0].tipo, "antes-de-voltar");
        let ruim = d.tmp.join("ruim.sql");
        fs::write(&ruim, "CREATE TABLE x (id INT);\nISTO NAO E SQL;\n").unwrap();
        thread::sleep(Duration::from_millis(1100)); // a pasta do backup leva a hora com segundos
        assert!(voltar(c, &daqui, "velho", &ruim, |_| {}).unwrap_err().contains("ficou como estava"));
        assert_eq!(q("SELECT uf FROM velho.pai").trim(), "RS", "backup ruim: volta o que estava");

        // raio-X: conta as repetidas da mesma conexão e devolve a configuração de antes
        let logs = d.tmp.join("logs");
        fs::create_dir_all(&logs).unwrap();
        q(&sql_consultas("lentas", true, &logs).unwrap());
        let antes = q("SELECT @@global.slow_query_log, @@global.slow_query_log_file, @@global.long_query_time, @@global.log_slow_filter");
        assert!(!raiox_ligado(c).unwrap());
        raiox_ligar(c, &logs).unwrap();
        assert!(raiox_ligado(c).unwrap());
        for ligar in [true, false] {
            assert!(mudar_consultas(c, "lentas", ligar, &logs).unwrap_err().contains("raio-X"));
        }
        mudar_consultas(c, "todas", false, &logs).unwrap();
        assert!(raiox_ligado(c).unwrap() && !ler_consultas(c).unwrap().lentas, "segue gravando, e a tela de Logs não o mostra como o registro de lentas");
        q(&(1..=6).map(|i| format!("SELECT uf FROM novo.pai WHERE id={i};")).collect::<String>());
        q("PREPARE s FROM 'SELECT nome FROM novo.a_filho WHERE nome=?'; SET @n='x'; EXECUTE s USING @n");
        let r = raiox_parar(c, &logs).unwrap();
        let acha = |t: &str| r.consultas.iter().find(|g| g.sql == t).unwrap_or_else(|| panic!("{t}: {:#?}", r.consultas)).clone();
        assert_eq!(acha("SELECT uf FROM novo.pai WHERE id=?").na_pagina, 6);
        assert_eq!(acha("SELECT nome FROM novo.a_filho WHERE nome=?").vezes, 1);
        assert_eq!(q("SELECT @@global.slow_query_log, @@global.slow_query_log_file, @@global.long_query_time, @@global.log_slow_filter"), antes);
        assert!(!logs.join(RAIO_X).exists(), "o arquivo tem os valores das consultas: não fica");
    }

    // Nomes que o backup confundia ou não lia: cada banco tem o seu arquivo e volta com os dados dele.
    #[test]
    #[ignore = "sobe um MariaDB descartável: rode `cargo test bancos_real -- --ignored`"]
    fn bancos_real_nome_com_simbolo_e_acento() {
        let mut d = descartavel("nomes");
        d.c.backups = fwd(&d.tmp.join("cópias do José"));
        let c = &d.c;
        let q = |s: &str| sql(c, c.mysql_port, s).unwrap();
        // sem o ł no charset do Windows, łoja viraria loja
        let nomes = ["loja-nova", "loja_nova", "loja", "łoja", "ação", "čaj à parte"];
        for n in nomes {
            q(&format!("CREATE DATABASE `{n}`; CREATE TABLE `{n}`.t (nome VARCHAR(40)) CHARACTER SET utf8mb4; INSERT INTO `{n}`.t VALUES ('{n}')"));
        }
        let dono = |n: &str| q(&format!("SELECT nome FROM `{n}`.t")).trim().to_string();

        backup_automatico(c).unwrap();
        let salvos = ler_backups(Path::new(&c.backups)).remove(0).arquivos;
        let mut bancos: Vec<&str> = salvos.iter().map(|a| a.banco.as_str()).collect();
        let mut todos = nomes.to_vec();
        bancos.sort();
        todos.sort();
        assert_eq!(bancos, todos);
        let daqui = servidor(c).unwrap();
        for n in nomes {
            q(&format!("UPDATE `{n}`.t SET nome='depois'"));
            let arq = &salvos.iter().find(|a| a.banco == n).unwrap().caminho;
            voltar(c, &daqui, n, Path::new(arq), |_| {}).unwrap();
            assert_eq!(dono(n), n);
        }
        apagar_com_backup(c, &daqui, "ação").unwrap();
        assert!(!user_dbs(c, c.mysql_port).unwrap().contains(&"ação".to_string()));
        assert_eq!(dono("loja-nova"), "loja-nova", "os outros ficam");
    }

    // Uma vez só: o SQL da comparação passa também as colunas de texto para o charset do modelo, com os dados.
    #[test]
    #[ignore = "sobe um MariaDB descartável: rode `cargo test bancos_real -- --ignored`"]
    fn bancos_real_compara_charset_das_colunas() {
        let d = descartavel("charset");
        let c = &d.c;
        let q = |s: &str| sql(c, c.mysql_port, s).unwrap();
        for (db, ch) in [("novo", "utf8mb4"), ("velho", "latin1")] {
            q(&format!("CREATE DATABASE {db} CHARACTER SET {ch}; USE {db}; CREATE TABLE pai (sigla VARCHAR(5) PRIMARY KEY);\
               CREATE TABLE t (id INT, nome VARCHAR(20) NOT NULL DEFAULT 'x', obs TEXT, tipo ENUM('a','b'), fixo VARCHAR(5) CHARACTER SET ascii, pai VARCHAR(5), KEY k (nome), CONSTRAINT fk FOREIGN KEY (pai) REFERENCES pai (sigla));\
               INSERT INTO pai VALUES ('çá'); INSERT INTO t VALUES (1,'ação','é','b','z','çá')"));
        }
        let dif = || diferenca(&estrutura(c, "novo").unwrap(), &estrutura(c, "velho").unwrap());
        let v = dif().join("\n");
        q(&format!("USE velho; SET FOREIGN_KEY_CHECKS=0; {v}"));
        assert!(dif().is_empty(), "sobrou: {:#?}", dif());
        assert!(!v.contains("`fixo`") && !v.contains("`id`"), "só as que seguem a tabela: {v}");
        assert_eq!(q("SELECT DISTINCT CHARACTER_SET_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='velho' AND COLUMN_NAME IN ('nome','obs','tipo','sigla','pai')").trim(), "utf8mb4");
        assert_eq!(q("SELECT nome, obs, tipo, fixo, pai FROM velho.t").trim(), "ação\té\tb\tz\tçá");
        assert!(q("SHOW CREATE TABLE velho.t").contains("CONSTRAINT `fk` FOREIGN KEY"), "a chave estrangeira voltou");
    }

    // Copiar, apagar com backup, restaurar sem o original, backup automático e registro de consultas.
    #[test]
    #[ignore = "sobe um MariaDB descartável: rode `cargo test bancos_real -- --ignored`"]
    fn bancos_real_copia_apaga_restaura_e_registra() {
        let d = descartavel("bancos");
        let c = &d.c;
        let q = |s: &str| sql(c, c.mysql_port, s).unwrap();
        // O ALTER no fim deixa a procedure com outro charset: é o caso em que o mysqldump escreve `ALTER DATABASE loja`.
        q("CREATE DATABASE loja CHARACTER SET latin1; USE loja; CREATE TABLE t (id INT, nome VARCHAR(20)); INSERT INTO t VALUES (1,'ana');\
           CREATE VIEW v AS SELECT id FROM t; CREATE TRIGGER tg BEFORE INSERT ON t FOR EACH ROW SET NEW.nome = UPPER(NEW.nome);\
           CREATE PROCEDURE p() SELECT COUNT(*) FROM t; ALTER DATABASE loja CHARACTER SET utf8mb4");
        let conta = |banco: &str| q(&format!("SELECT COUNT(*) FROM {banco}.t")).trim().to_string();

        // copiar: dump + importação filtrada, com view, trigger e procedure indo junto e apontando pra cópia
        let arq = d.tmp.join("copia.sql");
        dump_um(c, "loja", &arq).unwrap();
        assert!(fs::read_to_string(&arq).unwrap().contains("ALTER DATABASE `loja`"), "o caso difícil está no arquivo");
        importar_novo(c, &arq, "loja_copia", |_| {}).unwrap();
        assert_eq!(conta("loja_copia"), "1");
        assert_eq!(q("SELECT COUNT(*) FROM loja_copia.v").trim(), "1");
        assert!(!q("SELECT VIEW_DEFINITION FROM information_schema.VIEWS WHERE TABLE_SCHEMA='loja_copia'").contains("`loja`."), "a view aponta pra cópia");
        assert_eq!(q("CALL loja_copia.p()").trim(), "1");
        q("INSERT INTO loja_copia.t VALUES (2,'bia')");
        assert_eq!(q("SELECT nome FROM loja_copia.t WHERE id=2").trim(), "BIA", "o trigger veio junto");
        assert_eq!(conta("loja"), "1", "mexer na cópia não chega no original");

        // apagar: o backup vem antes, e sem o backup o banco fica
        let daqui = servidor(c).unwrap();
        assert!(apagar_com_backup(c, &daqui, "nao_existe").unwrap_err().contains("saiu da lista"));
        assert!(apagar_com_backup(c, &daqui, "mysql").unwrap_err().contains("saiu da lista"), "banco do sistema não é apagado");
        let mut sem_pasta = c.clone();
        let arquivo_no_caminho = d.tmp.join("arquivo-no-caminho");
        fs::write(&arquivo_no_caminho, "x").unwrap();
        sem_pasta.backups = fwd(&arquivo_no_caminho.join("backups"));
        assert!(apagar_com_backup(&sem_pasta, &daqui, "loja").unwrap_err().contains("continua aqui"));
        assert_eq!(conta("loja"), "1", "o backup falhou: nada foi apagado");
        let dir = apagar_com_backup(c, &daqui, "loja").unwrap();
        assert!(!q("SHOW DATABASES").lines().any(|l| l == "loja"));

        // restaurar com o original fora do ar: o ALTER DATABASE `loja` daria erro se não fosse pulado
        importar_novo(c, &dir.join("loja.sql"), "loja_volta", |_| {}).unwrap();
        assert_eq!(conta("loja_volta"), "1");
        assert_eq!(q("CALL loja_volta.p()").trim(), "1");
        assert!(!q("SHOW DATABASES").lines().any(|l| l == "loja"), "restaurar nunca recria o original");

        // automático: um .sql por banco, e a pasta entra na lista
        backup_automatico(c).unwrap();
        let pasta = Path::new(&c.backups);
        assert!(!precisa_automatico(pasta));
        let lista = ler_backups(pasta);
        let auto = lista.iter().find(|b| b.tipo == "automatico").unwrap();
        assert_eq!(auto.arquivos.iter().map(|a| a.banco.as_str()).collect::<Vec<_>>(), ["loja_copia", "loja_volta"]);

        // um banco com view quebrada não derruba o backup dos outros, e nada pela metade fica na pasta
        q("CREATE DATABASE quebrado; USE quebrado; CREATE TABLE x (id INT); CREATE VIEW vx AS SELECT id FROM x; DROP TABLE x");
        let destino = pasta.join("db-20260101-000000");
        let e = salvar_bancos(c, &["quebrado".to_string(), "loja_copia".to_string()], &destino).unwrap_err();
        assert!(e.contains("Salvei 1 de 2") && e.contains("'quebrado'"), "{e}");
        assert!(destino.join("loja_copia.sql").exists() && !destino.join("quebrado.sql").exists());
        let so_ele = pasta.join("db-20260102-000000");
        assert!(salvar_bancos(c, &["quebrado".to_string()], &so_ele).is_err());
        assert!(!so_ele.exists() && !pasta.join(".parcial-db-20260102-000000").exists(), "nada salvo: nada na lista");
        assert!(apagar_com_backup(c, &daqui, "quebrado").unwrap_err().contains("continua aqui"), "sem backup, não apaga");
        assert_eq!(q("SHOW DATABASES LIKE 'quebrado'").trim(), "quebrado");

        // consultas: ligar, ver no arquivo, desligar
        let logs = d.tmp.join("logs");
        fs::create_dir_all(&logs).unwrap();
        assert_eq!(ler_consultas(c).unwrap(), Consultas { lentas: false, todas: false });
        q(&sql_consultas("todas", true, &logs).unwrap());
        q(&sql_consultas("lentas", true, &logs).unwrap());
        assert_eq!(ler_consultas(c).unwrap(), Consultas { lentas: true, todas: true });
        q("SELECT 'marca-do-teste', SLEEP(0.6)");
        let todas = fs::read_to_string(logs.join("mysql-consultas.log")).unwrap();
        let lentas = fs::read_to_string(logs.join("mysql-lentas.log")).unwrap();
        assert!(todas.contains("marca-do-teste") && lentas.contains("marca-do-teste"), "{todas}\n{lentas}");
        q(&sql_consultas("todas", false, &logs).unwrap());
        q(&sql_consultas("lentas", false, &logs).unwrap());
        assert_eq!(ler_consultas(c).unwrap(), Consultas { lentas: false, todas: false });
        assert!(sql_consultas("outra", true, &logs).is_err());
    }
}
