// Xdebug: liga/desliga comentando a linha zend_extension do php.ini do PHP ativo.
// Sem uma linha que sirva (nenhuma, ou a DLL dela sumiu da ext), baixa do xdebug.org a versão certa para o PHP ativo
// e escreve o bloco [xdebug] de novo.
use super::*;

// Xdebug de cada PHP (xdebug.org/docs/compat; as DLLs conferidas em xdebug.org/files): no PHP 8, o mais novo; nos
// antigos, o último que saiu para eles. ponytail: versões fixas, como os outros componentes; troque aqui pra atualizar
fn versao(php: (u32, u32)) -> Option<&'static str> {
    Some(match php {
        (8, _) => "3.5.3",
        (7, 2..=4) => "3.1.6",
        (7, 1) => "2.9.8",
        (7, 0) => "2.6.1",
        (5, 6) => "2.5.5",
        _ => return None,
    })
}

// O Xdebug 2 (PHP 5.6 ao 7.1) usa outros nomes no php.ini (remote_*) e o gatilho de antes.
fn xdebug2(php: &str) -> bool {
    dbtools::versao_numeros(php).is_some_and(|v| v < (7, 2))
}

fn ini(c: &Cfg) -> PathBuf {
    Path::new(&c.bin).join("php").join(&c.php).join("php.ini")
}

fn eh_xdebug(l: &str) -> bool {
    let t = l.trim_start_matches([';', ' ', '\t']).to_ascii_lowercase();
    t.starts_with("zend_extension") && t.contains("xdebug")
}

fn comentada(l: &str) -> bool {
    l.trim_start().starts_with(';')
}

fn ativo(txt: &str) -> bool {
    txt.lines().any(|l| eh_xdebug(l) && !comentada(l))
}

pub fn ligado(c: &Cfg) -> bool {
    fs::read_to_string(ini(c)).map(|t| ativo(&t)).unwrap_or(false)
}

// Ligar: descomenta só a 1ª linha (duas carregariam o Xdebug 2x). Desligar: comenta todas. None = não há linha.
fn trocar(txt: &str, ligar: bool) -> Option<String> {
    if !txt.lines().any(eh_xdebug) {
        return None;
    }
    let mut feito = false;
    let linhas: Vec<String> = txt
        .lines()
        .map(|l| {
            if !eh_xdebug(l) {
                l.to_string()
            } else if ligar && comentada(l) && !feito {
                feito = true;
                l.trim_start_matches([';', ' ', '\t']).to_string()
            } else if !ligar && !comentada(l) {
                format!(";{l}")
            } else {
                l.to_string()
            }
        })
        .collect();
    Some(linhas.join("\n") + "\n")
}

// A DLL que a linha carrega está lá? Vale "xdebug", "php_xdebug.dll", o nome inteiro ou o caminho completo.
fn dll_existe(ext: &Path, linha: &str) -> bool {
    let Some((_, v)) = linha.split_once('=') else { return false };
    let v = v.split(';').next().unwrap_or("").trim().trim_matches('"');
    !v.is_empty() && [ext.join(v), ext.join(format!("{v}.dll")), ext.join(format!("php_{v}.dll"))].iter().any(|p| p.is_file())
}

// Tira o bloco antigo inteiro (a linha, as configurações xdebug.* e o [xdebug]): as de uma versão não servem na outra.
fn sem_xdebug(txt: &str) -> String {
    txt.lines()
        .filter(|l| {
            let t = l.trim_start_matches([';', ' ', '\t']).trim_end().to_ascii_lowercase();
            !(eh_xdebug(l) || t.starts_with("xdebug.") || t == "[xdebug]")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn bloco(nome: &str, v2: bool) -> String {
    if v2 {
        format!("[xdebug]\nzend_extension={nome}\nxdebug.remote_enable=1\nxdebug.remote_port=9003\n")
    } else {
        format!("[xdebug]\nzend_extension={nome}\nxdebug.mode=debug,develop\nxdebug.start_with_request=trigger\nxdebug.client_port=9003\n")
    }
}

// "php-8.4.13-nts-Win32-vs17-x64" -> ("8.4", "nts", "vs17"). Os zips antigos escrevem "VC15": o nome da DLL é em minúsculas.
fn partes(php: &str) -> Option<(String, &'static str, String)> {
    let php = php.to_ascii_lowercase();
    let p: Vec<&str> = php.split('-').collect();
    let mm = p.get(1)?.split('.').take(2).collect::<Vec<_>>().join(".");
    let vs = p.iter().find(|x| x.starts_with("vs") || x.starts_with("vc"))?;
    let ts = if p.contains(&"nts") { "nts" } else { "ts" };
    Some((mm, ts, vs.to_string()))
}

// "php-8.4.13-nts-Win32-vs17-x64" -> "8.4-nts-vs17": o pedaço que as DLLs de extensão levam no nome
pub fn alvo(php: &str) -> Option<String> {
    let (mm, ts, vs) = partes(php)?;
    Some(format!("{mm}-{ts}-{vs}"))
}

// "php-8.4.13-nts-Win32-vs17-x64" -> "php_xdebug-3.5.3-8.4-nts-vs17-x86_64.dll"
// "php-7.4.33-nts-Win32-vc15-x64" -> "php_xdebug-3.1.6-7.4-vc15-nts-x86_64.dll" (até o 3.1, o nts vinha depois e o ts sumia)
fn dll(php: &str) -> Option<String> {
    let v = versao(dbtools::versao_numeros(php)?)?;
    let (mm, ts, vs) = partes(php)?;
    Some(if v.starts_with("3.5") {
        format!("php_xdebug-{v}-{mm}-{ts}-{vs}-x86_64.dll")
    } else {
        format!("php_xdebug-{v}-{mm}-{vs}{}-x86_64.dll", if ts == "nts" { "-nts" } else { "" })
    })
}

// A DLL a usar: a da tabela (baixada do xdebug.org se faltar). Sem ela, a php_xdebug*.dll que você pôs na ext.
fn dll_para_ligar(c: &Cfg, ext: &Path) -> Result<String, String> {
    let manual = || {
        fs::read_dir(ext).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).find(|n| {
            let n = n.to_ascii_lowercase();
            n.starts_with("php_xdebug") && n.ends_with(".dll")
        })
    };
    let Some(nome) = dll(&c.php) else {
        return manual().ok_or_else(|| {
            format!("O Elefante ainda não sabe qual Xdebug serve para o {}. Baixe a DLL certa em xdebug.org/download, copie para {} e ligue de novo.", c.php, fwd(ext))
        });
    };
    let _t = components::BAIXANDO.lock().unwrap_or_else(|e| e.into_inner()); // pela bandeja e pela janela juntas, o 2º pedido acha a DLL pronta
    if ext.join(&nome).is_file() {
        return Ok(nome);
    }
    match components::baixar_para(c, &format!("https://xdebug.org/files/{nome}"), &ext.join(&nome)) {
        Ok(_) => Ok(nome),
        Err(e) => {
            manual().ok_or_else(|| {
                format!("O {nome} ficou sem baixar do xdebug.org. Confira a internet e ligue de novo, ou baixe esse arquivo em xdebug.org/download, copie para {} e ligue de novo.\n{e}", fwd(ext))
            })
        }
    }
}

// Liga se estiver desligado e vice-versa; devolve o novo estado. Quem chama reinicia o servidor web.
pub fn alternar(c: &Cfg) -> Result<bool, String> {
    let f = ini(c);
    let ler = || fs::read_to_string(&f).map_err(|e| format!("Não consegui ler {}: {e}", fwd(&f)));
    let txt = ler()?;
    let ligar = !ativo(&txt);
    let ext = Path::new(&c.bin).join("php").join(&c.php).join("ext");
    // ligar religa a 1ª linha: só se a DLL dela ainda estiver na ext
    let serve = txt.lines().find(|l| eh_xdebug(l)).is_some_and(|l| dll_existe(&ext, l));
    let novo = match trocar(&txt, ligar) {
        Some(t) if !ligar || serve => t,
        _ => {
            let nome = dll_para_ligar(c, &ext)?;
            // lê de novo: a espera pode ser longa, e a instalação de uma extensão grava neste arquivo
            format!("{}\n\n{}", sem_xdebug(&ler()?).trim_end(), bloco(&nome, xdebug2(&c.php)))
        }
    };
    fs::write(&f, novo).map_err(|e| e.to_string())?;
    Ok(ligar)
}

// Botão da janela e item da bandeja: alterna e reinicia o servidor web (se estiver rodando) pra valer já.
pub fn trocar_e_recarregar(st: &App) -> Result<String, String> {
    let c = load_cfg(&st.home);
    let on = alternar(&c)?;
    do_reload(st)?;
    Ok(if !on {
        "Xdebug desligado.".to_string()
    } else {
        let gatilho = if xdebug2(&c.php) { "XDEBUG_SESSION_START" } else { "XDEBUG_TRIGGER" };
        format!("Xdebug ligado (porta 9003). Para depurar, use ?{gatilho}=1 na URL ou a extensão Xdebug Helper do navegador.")
    })
}

#[tauri::command(async)]
pub fn xdebug_toggle(st: State<App>) -> Result<String, String> {
    trocar_e_recarregar(&st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nome_da_dll_pela_pasta_do_php() {
        assert_eq!(dll("php-8.4.13-Win32-vs17-x64").unwrap(), "php_xdebug-3.5.3-8.4-ts-vs17-x86_64.dll");
        assert_eq!(dll("php-8.3.2-nts-Win32-vs16-x64").unwrap(), "php_xdebug-3.5.3-8.3-nts-vs16-x86_64.dll");
        assert_eq!(dll("php-7.4.33-Win32-vc15-x64").unwrap(), "php_xdebug-3.1.6-7.4-vc15-x86_64.dll");
        assert_eq!(dll("php-7.2.34-nts-Win32-VC15-x64").unwrap(), "php_xdebug-3.1.6-7.2-vc15-nts-x86_64.dll", "o VC15 dos zips antigos");
        assert_eq!(dll("php-7.1.33-Win32-vc14-x64").unwrap(), "php_xdebug-2.9.8-7.1-vc14-x86_64.dll");
        assert_eq!(dll("php-7.0.33-Win32-vc14-x64").unwrap(), "php_xdebug-2.6.1-7.0-vc14-x86_64.dll");
        assert_eq!(dll("php-5.6.40-nts-Win32-vc11-x64").unwrap(), "php_xdebug-2.5.5-5.6-vc11-nts-x86_64.dll");
        assert!(dll("php-5.5.38-Win32-vc11-x64").is_none() && dll("php8").is_none());
        assert!(xdebug2("php-7.1.33-Win32-vc14-x64") && !xdebug2("php-7.2.34-Win32-vc15-x64"));
    }

    #[test]
    fn liga_e_desliga_sem_duplicar() {
        let ini = "[PHP]\n;zend_extension=xdebug-a\n;zend_extension=xdebug-b\nxdebug.mode=debug\n";
        let on = trocar(ini, true).unwrap();
        assert!(ativo(&on));
        assert_eq!(on.lines().filter(|l| eh_xdebug(l) && !comentada(l)).count(), 1, "só a 1ª linha volta");
        let off = trocar(&on, false).unwrap();
        assert!(!ativo(&off));
        assert!(off.contains("xdebug.mode=debug"), "as outras configurações ficam");
        assert!(trocar("[PHP]\nextension=curl\n", true).is_none());
    }

    #[test]
    fn linha_sem_dll_vira_o_bloco_da_versao_certa() {
        let h = std::env::temp_dir().join(format!("elefante-teste-xdebug-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        let php = "php-5.6.40-Win32-vc11-x64";
        let ext = h.join("php").join(php).join("ext");
        fs::create_dir_all(&ext).unwrap();
        let c = Cfg { bin: fwd(&h), php: php.into(), ..Cfg::default() };
        // a DLL da tabela já está na ext: nada de download
        fs::write(ext.join("php_xdebug-2.5.5-5.6-vc11-x86_64.dll"), "").unwrap();
        let ini = ext.parent().unwrap().join("php.ini");
        fs::write(&ini, "[PHP]\nextension=curl\n\n[xdebug]\n;zend_extension=php_xdebug-3.5.3-8.4-ts-vs17-x86_64.dll\nxdebug.mode=debug\n").unwrap();

        assert!(alternar(&c).unwrap());
        let txt = fs::read_to_string(&ini).unwrap();
        assert_eq!(txt, "[PHP]\nextension=curl\n\n[xdebug]\nzend_extension=php_xdebug-2.5.5-5.6-vc11-x86_64.dll\nxdebug.remote_enable=1\nxdebug.remote_port=9003\n");
        // a linha que aponta para uma DLL que existe só é comentada e religada, mesmo sendo outro nome
        assert!(!alternar(&c).unwrap());
        assert!(alternar(&c).unwrap());
        assert_eq!(fs::read_to_string(&ini).unwrap(), txt);
        assert!(dll_existe(&ext, "zend_extension=\"php_xdebug-2.5.5-5.6-vc11-x86_64.dll\" ; comentário"));
        assert!(!dll_existe(&ext, "zend_extension=xdebug"));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn ligar_mantem_a_extensao_instalada_durante_a_espera() {
        let h = std::env::temp_dir().join(format!("elefante-teste-xdebug-espera-{}", std::process::id()));
        let php = "php-8.4.13-Win32-vs17-x64";
        let ext = h.join("php").join(php).join("ext");
        fs::create_dir_all(&ext).unwrap();
        fs::write(ext.join(dll(php).unwrap()), "").unwrap();
        let ini = ext.parent().unwrap().join("php.ini");
        fs::write(&ini, "[PHP]\nextension=curl\n").unwrap();
        let c = Cfg { bin: fwd(&h), php: php.into(), ..Cfg::default() };
        let instalando = components::BAIXANDO.lock().unwrap();
        let txt = thread::scope(|s| {
            let t = s.spawn(|| alternar(&c));
            thread::sleep(Duration::from_millis(500)); // já leu o php.ini e espera a instalação
            fs::write(&ini, "[PHP]\nextension=curl\nextension=memcached\n").unwrap();
            drop(instalando);
            assert!(t.join().unwrap().unwrap());
            fs::read_to_string(&ini).unwrap()
        });
        let _ = fs::remove_dir_all(&h);
        assert!(ativo(&txt) && txt.contains("extension=memcached\n"), "{txt}");
    }
}
