// Menu da bandeja do sistema (clique direito no ícone do elefante).
// É reconstruído sozinho (watch) sempre que o estado muda: serviços ligados, sites, versões, PHP ativo.
use super::*;
use tauri::{
    menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    Emitter, Wry,
};

type Item = Box<dyn IsMenuItem<Wry>>;

fn it(app: &AppHandle, id: &str, text: &str, on: bool) -> tauri::Result<Item> {
    Ok(Box::new(MenuItem::with_id(app, id, text, on, None::<&str>)?))
}

fn sep(app: &AppHandle) -> tauri::Result<Item> {
    Ok(Box::new(PredefinedMenuItem::separator(app)?))
}

fn sub(app: &AppHandle, text: &str, items: Vec<Item>) -> tauri::Result<Item> {
    let refs: Vec<&dyn IsMenuItem<Wry>> = items.iter().map(|b| b.as_ref()).collect();
    Ok(Box::new(Submenu::with_items(app, text, true, &refs)?))
}

pub fn versions(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let st = app.state::<App>();
    let c = load_cfg(&st.home);
    let b = Path::new(&c.bin);
    let (ap, ng, my, rd, mc, mp, pg) =
        (running(&st, "apache"), running(&st, "nginx"), running(&st, "mysql"), running(&st, "redis"), running(&st, "memcached"), running(&st, "mailpit"), running(&st, "postgres"));
    let (mp_ok, rd_ok, mc_ok, pg_ok) = (mailpit_exe(&c).is_some(), redis_exe(&c).is_some(), memcached_exe(&c).is_some(), postgres_exe(&c).is_some());
    let marca = |on: bool, n: &str| if on { format!("✔ {n}") } else { format!("    {n}") };
    let liga = |on: bool| if on { "Parar" } else { "Iniciar" };

    // Elefante
    let elefante = sub(app, "Elefante", vec![
        it(app, "show", "Abrir janela", true)?,
        it(app, "reload", "Recarregar sites", true)?,
        sep(app)?,
        it(app, "open:config", "Editar config.json", true)?,
        it(app, "folder:home", "Pasta de configuração", true)?,
        it(app, "folder:bin", "Pasta bin", true)?,
        sep(app)?,
        it(app, "about", "Sobre o Elefante (criado por Rick-Dev-Br)", true)?,
    ])?;

    // www: um item por site + a pasta
    let mut sites: Vec<Item> = Vec::new();
    for s in list_sites(&c) {
        sites.push(it(app, &format!("site:{}", s.name), &s.name, true)?);
    }
    if sites.is_empty() {
        sites.push(it(app, "noop", "(nenhum site)", false)?);
    }
    sites.push(sep(app)?);
    sites.push(it(app, "folder:www", "Abrir pasta dos sites", true)?);
    let www = sub(app, "Sites", sites)?;

    let novo = sub(app, "Criar rapidamente um website", vec![
        it(app, "new:blank", "Vazio", true)?,
        it(app, "new:laravel", "Laravel", true)?,
        it(app, "new:symfony", "Symfony", true)?,
        it(app, "new:wordpress", "WordPress", true)?,
    ])?;

    let ferramentas = sub(app, "Ferramentas", vec![
        it(app, "term", "Terminal", true)?,
        it(app, "db", "Banco de dados (HeidiSQL)", true)?,
        it(app, "adminer", "Banco pelo navegador (Adminer)", true)?,
        it(app, "dbbackup", "Backup de todos os bancos", my)?,
        it(app, "trust", "Confiar no HTTPS", true)?,
        it(app, "firewall-ui", "Bloqueio de rede (Firewall)…", true)?,
        sep(app)?,
        it(app, "path:add", "Recarregar o PATH do Windows (tira o antigo e põe as versões ativas)", true)?,
        it(app, "path:del", "Tirar o Elefante do PATH do Windows", true)?,
        sep(app)?,
        it(app, "limpeza-ui", "Limpar temporários (logs, sessões e cache dos projetos)…", true)?,
        it(app, "folder:logs", "Pasta de logs", true)?,
    ])?;

    // Processos do painel (php artisan serve, npm run dev...): um item por processo, ✔ quando rodando
    let mut pr: Vec<Item> = Vec::new();
    for p in procs::load(&st.home) {
        let on = procs::is_running(&st, &p.id);
        pr.push(it(app, &format!("proc:{}", p.id), &marca(on, &p.name), true)?);
    }
    if pr.is_empty() {
        pr.push(it(app, "noop", "(nenhum processo cadastrado)", false)?);
    }
    pr.push(sep(app)?);
    pr.push(it(app, "procs-ui", "Gerenciar processos…", true)?);
    let processos = sub(app, "Processos", pr)?;

    // Apache e Nginx: mesmo submenu, cada um com o arquivo gerado, os logs e a pasta dele
    let web = |id: &str, nome: &str, on: bool, conf: &str| -> tauri::Result<Item> {
        sub(app, &marca(on, nome), vec![
            it(app, &format!("svc:{id}"), liga(on), true)?,
            it(app, "reload", "Recarregar sites (reinicia)", on)?,
            sep(app)?,
            it(app, &format!("open:{id}-conf"), &format!("Abrir {conf} (gerado)"), true)?,
            it(app, &format!("open:{id}-extra"), "Minha configuração", true)?,
            it(app, &format!("open:log-{id}-error"), "Log de erros", true)?,
            it(app, &format!("open:log-{id}-access"), "Log de acessos", true)?,
            sep(app)?,
            it(app, &format!("folder:{id}"), &format!("Pasta do {nome}"), true)?,
        ])
    };
    let apache = web("apache", "Apache", ap, "httpd.conf")?;
    let nginx = web("nginx", "Nginx", ng, "nginx.conf")?;

    let redis = sub(app, &marca(rd, "Redis"), vec![
        it(app, "svc:redis", if rd_ok { liga(rd) } else { "Redis não encontrado em bin" }, rd_ok)?,
        sep(app)?,
        it(app, "open:log-redis", "Log", true)?,
    ])?;

    let memcached = sub(app, &marca(mc, "Memcached"), vec![
        it(app, "svc:memcached", if mc_ok { liga(mc) } else { "Memcached não encontrado em bin" }, mc_ok)?,
        sep(app)?,
        it(app, "open:log-memcached", "Log", true)?,
    ])?;

    let mariadb = sub(app, &marca(my, "MariaDB"), vec![
        it(app, "svc:mysql", liga(my), true)?,
        it(app, "db", "Banco de dados (HeidiSQL)", true)?,
        sep(app)?,
        it(app, "open:mysql-extra", "Minha configuração (my.ini)", true)?,
        it(app, "open:log-mysql", "Log", true)?,
        it(app, "folder:mysql-data", "Pasta de dados", true)?,
    ])?;

    let postgres = sub(app, &marca(pg, "PostgreSQL"), vec![
        it(app, "svc:postgres", if pg_ok { liga(pg) } else { "PostgreSQL não encontrado em bin" }, pg_ok)?,
        sep(app)?,
        it(app, "open:log-postgres", "Log", true)?,
        it(app, "folder:postgres-data", "Pasta de dados", true)?,
    ])?;

    let mailpit = sub(app, &marca(mp, "Mailpit"), vec![
        it(app, "svc:mailpit", if mp_ok { liga(mp) } else { "Mailpit não encontrado em bin" }, mp_ok)?,
        it(app, "url:mailpit", "Abrir caixa de e-mails", mp)?,
        sep(app)?,
        it(app, "open:log-mailpit", "Log", true)?,
    ])?;

    // versões instaladas: o ✔ é a ativa, e o clique troca (Node e Python: terminal, processos e PATH)
    let lista = |qual: &str, dir: &str, ativa: String| -> tauri::Result<Vec<Item>> {
        let mut v: Vec<Item> = Vec::new();
        for n in versoes_de(&c, qual) {
            let rotulo = format!("{}{}", if n == ativa { "✔ " } else { "    " }, n);
            v.push(it(app, &format!("{qual}:{n}"), &rotulo, true)?);
        }
        if v.is_empty() {
            v.push(it(app, "noop", "(nenhuma versão encontrada)", false)?);
        }
        v.push(sep(app)?);
        v.push(it(app, &format!("folder:{dir}"), "Abrir pasta", true)?);
        Ok(v)
    };
    let node = sub(app, "Node.js", lista("node", "nodejs", nome_da_pasta(node_dir(&c)))?)?;
    let python = sub(app, "Python", lista("python", "python", nome_da_pasta(components::python_dir(&c)))?)?;

    // Todo PHP roda nos dois servidores: TS pelo módulo do Apache (da mesma família), o resto pelo php-cgi (apache::conf_php).
    let mut phps: Vec<Item> = Vec::new();
    for v in versions(&b.join("php")) {
        let rotulo = format!("{}{}", if v == c.php { "✔ " } else { "    " }, v);
        phps.push(it(app, &format!("php:{v}"), &rotulo, true)?);
    }
    phps.push(sep(app)?);
    phps.push(it(app, "xdebug", &marca(xdebug::ligado(&c), "Xdebug"), true)?);
    phps.push(it(app, "open:php-ini", "Abrir php.ini", true)?);
    phps.push(it(app, "folder:php", "Abrir pasta", true)?);
    let php = sub(app, "PHP", phps)?;

    let tudo = if tudo_no_ar(&st, &c) { "Parar ambiente" } else { "Iniciar ambiente" };
    let itens: Vec<Item> = vec![
        elefante, www, novo, ferramentas, processos,
        sep(app)?, apache, nginx, mariadb, postgres, redis, memcached,
        sep(app)?, mailpit,
        sep(app)?, node, php, python,
        sep(app)?, it(app, "all", tudo, true)?,
        sep(app)?, it(app, "prefs", "Preferências…", true)?, it(app, "quit", "Sair", true)?,
    ];
    let refs: Vec<&dyn IsMenuItem<Wry>> = itens.iter().map(|b| b.as_ref()).collect();
    Menu::with_items(app, &refs)
}

// Todos os marcados para o "Iniciar ambiente" estão ligados: aí o mesmo botão vira "Parar ambiente".
fn tudo_no_ar(st: &App, c: &Cfg) -> bool {
    let m = marcados(c);
    !m.is_empty() && m.iter().all(|s| running(st, s))
}

pub fn erro(app: &AppHandle, msg: &str) {
    extras::registrar(&app.state::<App>().home, msg);
    show(app);
    let _ = app.emit("erro", msg);
}

pub fn handle(app: &AppHandle, id: &str) {
    let (app, id) = (app.clone(), id.to_string());
    thread::spawn(move || {
        if let Err(e) = agir(&app, &id) {
            erro(&app, &e);
        }
    });
}

fn agir(app: &AppHandle, id: &str) -> Result<(), String> {
    let st = app.state::<App>();
    let c = load_cfg(&st.home);
    let b = Path::new(&c.bin);
    let logs = st.home.join("logs");
    match id {
        "noop" => {}
        "show" => show(app),
        "quit" => app.exit(0),
        "prefs" => {
            show(app);
            let _ = app.emit("abrir-preferencias", ());
        }
        "about" => {
            show(app);
            let _ = app.emit("sobre", ());
        }
        "procs-ui" => {
            show(app);
            let _ = app.emit("abrir-processos", ());
        }
        "firewall-ui" => {
            show(app);
            let _ = app.emit("abrir-firewall", ());
        }
        // a confirmação com a contagem é da janela: a bandeja só a abre
        "limpeza-ui" => {
            show(app);
            let _ = app.emit("abrir-limpeza", ());
        }
        "path:add" => {
            let msg = envpath::recarregar(&st.home, &c)?;
            show(app);
            let _ = app.emit("info", msg);
        }
        "path:del" => {
            let msg = if envpath::remover(&st.home, &c)? {
                "O Elefante saiu do PATH do Windows (o resto do PATH ficou igual)."
            } else {
                "O Elefante não tinha nada no PATH do Windows."
            };
            show(app);
            let _ = app.emit("info", msg);
        }
        "dbbackup" => {
            let msg = dbtools::db_backup(app.state::<App>())?;
            show(app);
            let _ = app.emit("info", msg);
        }
        x if x.starts_with("proc:") => {
            if procs::is_running(&st, &x[5..]) {
                procs::stop_proc(&st, &x[5..]);
            } else {
                procs::start_proc(&st, &x[5..])?;
            }
        }
        "reload" => do_reload(&st)?,
        "xdebug" => {
            let msg = xdebug::trocar_e_recarregar(&st)?;
            show(app);
            let _ = app.emit("info", msg);
        }
        "term" => open_terminal(&c, &c.www)?,
        "db" => open_heidi(&c)?,
        "adminer" => browse(&extras::adminer_url(&st)?)?,
        "trust" => trust(&st.home)?,
        "url:mailpit" => browse(&format!("http://127.0.0.1:{}/", c.mailpit_web_port))?,
        "all" => {
            if tudo_no_ar(&st, &c) {
                procs::stop_all(&st); // os processos antes: costumam usar o banco e o cache
                for s in SERVICES {
                    do_stop(&st, s); // para também o que foi ligado à mão sem estar marcado
                }
            } else {
                iniciar_marcados(app);
            }
        }
        "open:config" => notepad(&st.home.join("config.json"))?,
        "open:apache-conf" => notepad(&st.home.join("apache/httpd.conf"))?,
        "open:nginx-conf" => notepad(&st.home.join("nginx/nginx.conf"))?,
        "open:apache-extra" | "open:nginx-extra" => {
            let (web, modelo) = if id == "open:apache-extra" { ("apache", CONF_APACHE) } else { ("nginx", CONF_NGINX) };
            let extra = st.home.join(web).join("extra");
            fs::create_dir_all(extra.join("sites")).map_err(|e| e.to_string())?;
            notepad(&conf_do_usuario(&extra.join("geral.conf"), modelo)?)?
        }
        "open:mysql-extra" => notepad(&conf_do_usuario(&st.home.join("mysql/my.ini"), CONF_MYSQL)?)?,
        "open:log-apache-error" | "open:log-apache-access" | "open:log-nginx-error" | "open:log-nginx-access" => notepad(&logs.join(format!("{}.log", &id[9..])))?,
        "open:log-mysql" => notepad(&logs.join("mysql.out"))?,
        "open:log-postgres" => notepad(&logs.join("postgres.out"))?,
        "open:log-redis" => notepad(&logs.join("redis.out"))?,
        "open:log-memcached" => notepad(&logs.join("memcached.out"))?,
        "open:log-mailpit" => notepad(&logs.join("mailpit.out"))?,
        "open:php-ini" => notepad(&b.join("php").join(&c.php).join("php.ini"))?,
        "folder:home" => explorer(&fwd(&st.home))?,
        "folder:bin" => explorer(&c.bin)?,
        "folder:www" => explorer(&c.www)?,
        "folder:logs" => explorer(&fwd(&logs))?,
        "folder:apache" => explorer(&fwd(&b.join("apache").join(&c.apache)))?,
        "folder:nginx" => explorer(&fwd(&b.join("nginx").join(&c.nginx)))?,
        "folder:mysql-data" => explorer(&fwd(&st.home.join("mysql-data")))?,
        "folder:postgres-data" => explorer(&fwd(&st.home.join("postgres-data")))?,
        "folder:php" | "folder:nodejs" | "folder:python" => explorer(&fwd(&b.join(&id[7..])))?,
        x if x.starts_with("svc:") => {
            let s = &x[4..];
            if !SERVICES.contains(&s) {
                return Err("Serviço desconhecido.".into());
            }
            if running(&st, s) {
                do_stop(&st, s);
            } else {
                do_start(&st, s)?;
            }
        }
        x if x.starts_with("site:") => {
            let s = list_sites(&c).into_iter().find(|s| s.name == x[5..]).ok_or("Site não encontrado.")?;
            browse(&s.url)?;
        }
        x if x.starts_with("new:") => {
            show(app);
            let _ = app.emit("novo-projeto", &x[4..]);
        }
        x if x.starts_with("php:") => phpini::trocar_php(&st, &c, &x[4..])?,
        x if x.starts_with("node:") => {
            trocar_ferramenta(&st, "node", &x[5..])?;
        }
        x if x.starts_with("python:") => {
            trocar_ferramenta(&st, "python", &x[7..])?;
        }
        _ => {}
    }
    Ok(())
}

// Uma lista de sites que falhou só é tentada de novo se mudar: o aviso traz a janela para a frente, e repetido a cada
// ciclo atrapalharia quem está corrigindo o arquivo. O Recarregar sites tenta na hora.
fn recarregar_uma_vez(agora: String, visto: &mut String, falhou: &mut String, recarregar: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let estavel = agora == *visto;
    *visto = agora;
    if !estavel || visto == falhou {
        return Ok(());
    }
    recarregar().inspect_err(|_| falhou.clone_from(visto))
}

// Atualiza o menu da bandeja quando algo que ele mostra muda.
pub fn watch(app: AppHandle) {
    thread::spawn(move || {
        let mut ultimo = String::new();
        let mut visto = String::new(); // assinatura de sites vista no ciclo anterior (espera estabilizar)
        let mut falhou = String::new(); // assinatura que o recarregar recusou
        let mut env_visto = String::new();
        loop {
            thread::sleep(Duration::from_secs(2));
            let st = app.state::<App>();
            let c = load_cfg(&st.home);
            let b = Path::new(&c.bin);

            // Serviço ou processo que parou sem ninguém pedir: abre a janela com o aviso e o fim do log.
            // só este laço olha os php-cgi (sem o servidor deles, nem existem); o resto é olhado no fim do ciclo
            let cgis: Vec<String> = st.procs.lock().unwrap().keys().filter(|k| k.starts_with("php-cgi")).cloned().collect();
            for k in cgis {
                running(&st, &k);
            }
            let caidos = std::mem::take(&mut *st.caidos.lock().unwrap());
            // só numa queda, e não a cada ciclo: o recarregar para e volta o servidor, e ali o link público tem que seguir
            if caidos.iter().any(|s| s == "apache" || s == "nginx") {
                ngrok::conferir(&st);
            }
            for svc in caidos {
                erro(&app, &aviso_de_queda(&st, &svc));
            }

            // Versão ativa trocada (bandeja, Preferências ou config.json à mão) com a opção do PATH em SIM:
            // atualiza o PATH do Windows. Em NÃO, nunca mexe. Também roda ao abrir o app.
            let env = format!("{}{:?}", c.env_auto, envpath::pastas(&c));
            if env != env_visto {
                env_visto = env;
                if c.env_auto {
                    match envpath::aplicar(&st.home, &c) {
                        Ok(true) => {
                            let _ = app.emit("info", "PATH do Windows atualizado com as versões ativas.");
                        }
                        Ok(false) => {}
                        Err(e) => erro(&app, &format!("Não consegui atualizar o PATH do Windows: {e}")),
                    }
                }
            }

            // pasta nova (ou removida) em www com o Apache ou o Nginx no ar: refaz os sites sozinho.
            // Só age quando a lista ficou igual em 2 ciclos seguidos, p/ não reiniciar no meio de uma cópia.
            if running(&st, "apache") || running(&st, "nginx") {
                let agora = sites_signature(&c);
                if sites_mudaram(&st, &agora) {
                    if let Err(e) = recarregar_uma_vez(agora, &mut visto, &mut falhou, || do_reload(&st)) {
                        erro(&app, &e);
                    }
                } else {
                    falhou.clear();
                }
            }

            // running() de cada serviço aqui também é o que percebe quem caiu (vira aviso no próximo ciclo)
            let sig = format!(
                "{:?}{}{}{}{}|{}|{}|{}|{:?}{:?}|{:?}{:?}|{}|{:?}{}|{}",
                SERVICES.map(|s| running(&st, s)),
                mailpit_exe(&c).is_some(),
                postgres_exe(&c).is_some(),
                redis_exe(&c).is_some(),
                memcached_exe(&c).is_some(),
                list_sites(&c).iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(","),
                versions(&b.join("php")).join(","),
                c.php,
                versions(&b.join("nodejs")),
                node_dir(&c),
                versions(&b.join("python")),
                components::python_dir(&c),
                c.www,
                c.iniciar,
                xdebug::ligado(&c),
                procs::load(&st.home).iter().map(|p| format!("{}{}{}", p.id, p.name, procs::is_running(&st, &p.id))).collect::<Vec<_>>().join(","),
            );
            if sig != ultimo {
                ultimo = sig;
                let a = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if let (Some(t), Ok(m)) = (a.tray_by_id("main"), build(&a)) {
                        let _ = t.set_menu(Some(m));
                    }
                });
            }
        }
    });
}

const CONF_APACHE: &str = "\
# Suas regras do Apache, para todos os sites. O Elefante lê este arquivo e nunca o altera.
# Só para um site: crie sites/<nome da pasta>.conf ao lado deste arquivo.
# Depois de salvar: menu Apache > Recarregar sites.
#
# Exemplo:
# Timeout 600
";
const CONF_NGINX: &str = "\
# Suas regras do Nginx, para todos os sites. O Elefante lê este arquivo e nunca o altera.
# Só para um site: crie sites/<nome da pasta>.conf ao lado deste arquivo.
# O Nginx recusa o que o Elefante já define (client_max_body_size, location /...). Veja em nginx.conf.
# Depois de salvar: menu Nginx > Recarregar sites.
#
# Exemplo:
# gzip on;
";
const CONF_MYSQL: &str = "\
# Suas opções do MariaDB. O Elefante lê este arquivo e nunca o altera.
# A porta, a pasta de dados, o charset e o max_allowed_packet seguem os do Elefante.
# Depois de salvar: pare e inicie o MariaDB.
[mysqld]
# innodb_buffer_pool_size=1G
";

// Na primeira vez, cria o arquivo com a explicação. Depois, só devolve o caminho.
fn conf_do_usuario(f: &Path, modelo: &str) -> Result<PathBuf, String> {
    if !f.exists() {
        fs::create_dir_all(f.parent().unwrap_or(f)).map_err(|e| e.to_string())?;
        fs::write(f, modelo).map_err(|e| e.to_string())?;
    }
    Ok(f.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lista_de_sites_que_falhou_so_e_tentada_de_novo_se_mudar() {
        let (mut visto, mut falhou, mut tentativas) = (String::new(), String::new(), 0);
        let mut ciclo = |agora: &str| {
            recarregar_uma_vez(agora.into(), &mut visto, &mut falhou, || {
                tentativas += 1;
                Err("erro na conf".into())
            })
            .is_err()
        };
        assert_eq!(["a", "a", "a", "a"].map(&mut ciclo), [false, true, false, false], "espera estabilizar, avisa uma vez e para");
        assert_eq!(["b", "b", "b"].map(&mut ciclo), [false, true, false], "a lista mudou: tenta de novo");
        assert_eq!(tentativas, 2);
    }
}
