// Limpar temporários: logs, sessões do PHP, sobras de download e as pastas de cache dos projetos.
// Nunca toca em banco (mysql-data, postgres-data, redis-data, mailpit.db), certificados, config.json, procs.json nem backups:
// só entra nas pastas listadas em alvos().
use super::*;
use std::sync::{MutexGuard, TryLockError};

#[derive(Default)]
struct Alvos {
    arquivos: Vec<PathBuf>,
    pastas: Vec<PathBuf>, // subpastas, as de dentro antes: só saem se ficarem vazias
}

impl Alvos {
    // Arquivos de `dir` cujo nome passa no filtro; com `fundo`, também os das subpastas. O .gitignore fica sempre
    // (os frameworks versionam um em cada pasta de cache). Atalho e junção não são seguidos: ficam como estão.
    fn juntar(&mut self, dir: &Path, fundo: bool, filtro: &dyn Fn(&str) -> bool) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let (p, nome) = (e.path(), e.file_name().to_string_lossy().to_lowercase());
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() && fundo {
                self.juntar(&p, true, filtro);
                self.pastas.push(p);
            } else if t.is_file() && nome != ".gitignore" && filtro(&nome) {
                self.arquivos.push(p);
            }
        }
    }
}

fn alvos(home: &Path, c: &Cfg) -> Alvos {
    let mut a = Alvos::default();
    let tudo = |_: &str| true;
    a.juntar(&home.join("logs"), false, &|n| [".log", ".out", ".anterior"].iter().any(|x| n.ends_with(x)));
    a.juntar(&home.join("php-sessions"), false, &|n| n.starts_with("sess_"));
    a.juntar(&home.join("tmp"), true, &tudo);
    a.juntar(&home.join("apache"), false, &|n| n.starts_with("ssl_scache") || n == "httpd.pid");
    a.juntar(&home.join("nginx").join("temp"), true, &tudo);
    // sobra de uma extração de componente que parou no meio (components.rs extrai em <bin>\.tmp-<id>)
    for e in fs::read_dir(&c.bin).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(".tmp-") && e.file_type().is_ok_and(|t| t.is_dir()) {
            a.juntar(&e.path(), true, &tudo);
            a.pastas.push(e.path());
        }
    }
    for s in list_sites(c) {
        let d = Path::new(&s.dir);
        a.juntar(&d.join("storage/logs"), false, &|n| n.ends_with(".log"));
        for f in ["cache", "sessions", "views"] {
            a.juntar(&d.join("storage/framework").join(f), true, &tudo);
        }
        a.juntar(&d.join("bootstrap/cache"), false, &|n| n.ends_with(".php"));
    }
    a
}

fn bytes(arquivos: &[PathBuf]) -> u64 {
    arquivos.iter().filter_map(|f| fs::metadata(f).ok()).map(|m| m.len()).sum()
}

fn tamanho(b: u64) -> String {
    let mb = b as f64 / 1_048_576.0;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0).replace('.', ",")
    } else if mb >= 1.0 {
        format!("{mb:.1} MB").replace('.', ",")
    } else {
        format!("{} KB", b.div_ceil(1024))
    }
}

// Apaga e devolve (removidos, bytes liberados, que ficaram). O que o Windows trava conta como "ficou".
fn limpar(a: &Alvos) -> (usize, u64, usize) {
    let (mut n, mut b, mut ficou) = (0, 0, 0);
    for f in &a.arquivos {
        let len = fs::metadata(f).map(|m| m.len()).unwrap_or(0);
        match fs::remove_file(f) {
            Ok(()) => (n, b) = (n + 1, b + len),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => ficou += 1,
        }
    }
    for p in &a.pastas {
        let _ = fs::remove_dir(p); // só sai vazia: a que tem .gitignore ou arquivo travado fica
    }
    (n, b, ficou)
}

// Arquivo aberto fica travado pelo Windows, e apagar o log que um serviço escreve pode derrubá-lo.
fn exigir_parado(st: &App) -> Result<(), String> {
    let ids: Vec<String> = st.procs.lock().unwrap().keys().cloned().collect();
    if !st.iniciando.lock().unwrap().is_empty() || ids.iter().any(|k| running(st, k)) {
        return Err("Os temporários só saem com tudo parado. Pare os serviços e os processos no Painel e limpe de novo.".into());
    }
    Ok(())
}

// Segura os downloads enquanto limpa: a tmp e as .tmp-* da bin são deles.
fn sem_download() -> Result<MutexGuard<'static, ()>, String> {
    match components::BAIXANDO.try_lock() {
        Ok(t) => Ok(t),
        Err(TryLockError::Poisoned(e)) => Ok(e.into_inner()),
        Err(TryLockError::WouldBlock) => Err("Uma instalação está em andamento e usa os temporários. Espere ela terminar e limpe de novo.".into()),
    }
}

#[derive(Serialize)]
pub struct Resumo {
    arquivos: usize,
    tamanho: String,
}

// O que sairia, para a tela pedir confirmação. Não apaga nada.
#[tauri::command(async)]
pub fn limpeza_previa(st: State<App>) -> Result<Resumo, String> {
    exigir_parado(&st)?;
    let _t = sem_download()?;
    let a = alvos(&st.home, &load_cfg(&st.home));
    Ok(Resumo { arquivos: a.arquivos.len(), tamanho: tamanho(bytes(&a.arquivos)) })
}

// A lista é montada de novo aqui: entre a prévia e o clique, um serviço pode ter subido ou um log ter crescido.
#[tauri::command(async)]
pub fn limpeza_executar(st: State<App>) -> Result<String, String> {
    exigir_parado(&st)?;
    let _t = sem_download()?;
    let (n, b, ficou) = limpar(&alvos(&st.home, &load_cfg(&st.home)));
    let mut msg = if n == 0 && ficou == 0 { "Já estava tudo limpo.".to_string() } else { format!("Limpeza feita: {n} arquivo(s), {} liberados.", tamanho(b)) };
    if ficou > 0 {
        msg += &format!(" {ficou} arquivo(s) ficaram porque outro programa está usando. Feche esse programa e limpe de novo.");
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limpeza_espera_a_instalacao_em_andamento() {
        let _t = components::BAIXANDO.lock().unwrap();
        assert!(sem_download().unwrap_err().contains("instalação está em andamento"));
    }

    #[test]
    fn limpa_so_o_temporario_e_a_previa_bate_com_a_limpeza() {
        let r = std::env::temp_dir().join(format!("elefante-teste-temporarios-{}", std::process::id()));
        let _ = fs::remove_dir_all(&r);
        let (home, bin, www) = (r.join("home"), r.join("bin"), r.join("www"));
        let c = Cfg { bin: fwd(&bin), www: fwd(&www), ..Cfg::default() };
        let novo = |p: &Path, txt: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, txt).unwrap();
        };
        let site = www.join("loja");
        let sai = [
            home.join("logs/apache-error.log"),
            home.join("logs/mysql.out"),
            home.join("logs/mysql.anterior"),
            home.join("php-sessions/sess_abc"),
            home.join("tmp/php.zip"),
            home.join("tmp/x/y.txt"),
            home.join("apache/ssl_scache"),
            home.join("nginx/temp/client_body/0001"),
            bin.join(".tmp-php/php.exe"),
            site.join("storage/logs/laravel.log"),
            site.join("storage/framework/cache/data/ab/cd/123"),
            site.join("storage/framework/sessions/s1"),
            site.join("storage/framework/views/v.php"),
            site.join("bootstrap/cache/config.php"),
        ];
        let fica = [
            home.join("config.json"),
            home.join("procs.json"),
            home.join("mailpit.db"),
            home.join("mysql-data/ibdata1"),
            home.join("redis-data/dump.rdb"),
            home.join("ssl/ca.key"),
            home.join("apache/httpd.conf"),
            home.join("php-sessions/outro.txt"),
            bin.join("php/php-8.4/php.exe"),
            site.join("storage/logs/.gitignore"),
            site.join("storage/framework/cache/.gitignore"),
            site.join("storage/framework/cache/data/.gitignore"),
            site.join("storage/app/upload.pdf"),
            site.join("bootstrap/cache/.gitignore"),
            site.join("bootstrap/app.php"),
            site.join(".env"),
        ];
        for f in sai.iter().chain(&fica) {
            novo(f, "12345");
        }

        let a = alvos(&home, &c);
        assert_eq!((a.arquivos.len(), bytes(&a.arquivos)), (sai.len(), 5 * sai.len() as u64), "a prévia conta só o que vai sair");
        assert_eq!(limpar(&a), (sai.len(), 5 * sai.len() as u64, 0), "a limpeza remove o mesmo que a prévia contou");
        assert!(sai.iter().all(|f| !f.exists()));
        assert!(fica.iter().all(|f| f.exists()), "banco, config, certificado, upload e .gitignore ficam");
        assert!(!home.join("tmp/x").exists() && !bin.join(".tmp-php").exists() && !site.join("storage/framework/cache/data/ab").exists(), "subpasta vazia sai");
        assert!(home.join("tmp").exists() && site.join("storage/framework/cache/data").exists(), "a raiz da área e a pasta com .gitignore ficam");
        assert_eq!(alvos(&home, &c).arquivos.len(), 0, "segunda vez: nada a limpar");
        let _ = fs::remove_dir_all(&r);
    }

    #[test]
    fn tamanho_legivel() {
        assert_eq!(tamanho(0), "0 KB");
        assert_eq!(tamanho(1500), "2 KB");
        assert_eq!(tamanho(5 * 1_048_576 + 524_288), "5,5 MB");
        assert_eq!(tamanho(3 * 1_073_741_824), "3,0 GB");
    }
}
