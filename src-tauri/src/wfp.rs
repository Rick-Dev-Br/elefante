// Filtros próprios na WFP (Windows Filtering Platform), a camada onde o Firewall do Windows e os antivírus também
// trabalham: bloqueiam a saída de um programa mesmo quando outro firewall assume o lugar do do Windows.
// Só bloqueiam, nunca liberam o que outro programa barrou. Criar pede administrador.
use std::{ffi::c_void, net::IpAddr, ptr::{null, null_mut}};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Guid(u32, u16, u16, [u8; 8]);

const fn guid(v: u128) -> Guid {
    Guid((v >> 96) as u32, (v >> 80) as u16, (v >> 64) as u16, (v as u64).to_be_bytes())
}

const SAIDA_V4: Guid = guid(0xc38d57d1_05a7_4c33_904f_7fbceee60e82); // FWPM_LAYER_ALE_AUTH_CONNECT_V4
const SAIDA_V6: Guid = guid(0x4a72393b_319f_44bc_84c3_ba54dcb3b6b4); // FWPM_LAYER_ALE_AUTH_CONNECT_V6
const PROGRAMA: Guid = guid(0xd78e1e87_8644_4ea5_9437_d809ecefc971); // FWPM_CONDITION_ALE_APP_ID
const DESTINO: Guid = guid(0xb235ae9a_1d64_49b8_a44c_5ff3d9095045); // FWPM_CONDITION_IP_REMOTE_ADDRESS
const MARCAS: Guid = guid(0x632ce23b_5167_435c_86d7_e903684aa80c); // FWPM_CONDITION_FLAGS
const SUBCAMADA: Guid = guid(0x5b1c7a0e_3f54_4c1e_9a35_e1efa27e0001); // a do Elefante

const SESSAO_DINAMICA: u32 = 1; // FWPM_SESSION_FLAG_DYNAMIC: o Windows apaga os filtros quando o processo fecha
const DEFINITIVO: u32 = 8; // FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT: outro programa não desfaz o bloqueio
const BLOQUEAR: u32 = 0x1001; // FWP_ACTION_BLOCK
const AUTENTICACAO_WINDOWS: u32 = 10; // RPC_C_AUTHN_WINNT
const LOOPBACK: u64 = 1; // FWP_CONDITION_FLAG_IS_LOOPBACK
// FWP_MATCH_TYPE
const IGUAL: i32 = 0;
const NA_FAIXA: i32 = 5;
const SEM_A_MARCA: i32 = 8;
// FWP_DATA_TYPE
const VAZIO: Valor = Valor { tipo: 0, v: 0 };
const UINT32: i32 = 3;
const BYTES16: i32 = 11;
const BLOB: i32 = 12;
const FAIXA: i32 = 258;

#[repr(C)]
struct Blob {
    tam: u32,
    dados: *mut u8,
}

// FWP_VALUE0: a união de 8 bytes leva o número ou o ponteiro, conforme o tipo
#[repr(C)]
#[derive(Clone, Copy)]
struct Valor {
    tipo: i32,
    v: u64,
}

#[repr(C)]
struct Faixa {
    de: Valor,
    ate: Valor,
}

#[repr(C)]
struct Nomes {
    nome: *const u16,
    descricao: *const u16,
}

#[repr(C)]
struct Condicao {
    campo: Guid,
    compara: i32,
    valor: Valor,
}

#[repr(C)]
struct Acao {
    tipo: u32,
    chave: Guid,
}

#[repr(C)]
struct Sessao {
    chave: Guid,
    nomes: Nomes,
    flags: u32,
    espera_ms: u32,
    pid: u32,
    sid: *mut c_void,
    usuario: *mut u16,
    kernel: i32,
}

#[repr(C)]
struct Subcamada {
    chave: Guid,
    nomes: Nomes,
    flags: u32,
    provedor: *mut Guid,
    dados: Blob,
    peso: u16,
}

#[repr(C)]
struct Filtro {
    chave: Guid,
    nomes: Nomes,
    flags: u32,
    provedor: *mut Guid,
    dados: Blob,
    camada: Guid,
    subcamada: Guid,
    peso: Valor,
    n: u32,
    condicoes: *const Condicao,
    acao: Acao,
    contexto: [u64; 2],
    reservado: *mut Guid,
    id: u64,
    peso_final: Valor,
}

#[link(name = "fwpuclnt")]
extern "system" {
    fn FwpmEngineOpen0(servidor: *const u16, autenticacao: u32, identidade: *const c_void, sessao: *const Sessao, motor: *mut isize) -> u32;
    fn FwpmEngineClose0(motor: isize) -> u32;
    fn FwpmSubLayerAdd0(motor: isize, sub: *const Subcamada, sd: *const c_void) -> u32;
    fn FwpmFilterAdd0(motor: isize, filtro: *const Filtro, sd: *const c_void, id: *mut u64) -> u32;
    fn FwpmGetAppIdFromFileName0(arquivo: *const u16, id: *mut *mut Blob) -> u32;
    fn FwpmFreeMemory0(p: *mut *mut Blob);
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn certo(passo: &str, r: u32) -> Result<(), String> {
    if r == 0 { Ok(()) } else { Err(format!("{passo} (código 0x{r:08X})")) }
}

// "1.0.0.0-9.255.255.255", "10.0.0.0/24", "2000::/3" ou "10.0.0.98" -> primeiro e último endereço
fn faixa(texto: &str) -> Result<(IpAddr, IpAddr), String> {
    let ip = |s: &str| s.parse::<IpAddr>().map_err(|_| format!("endereço estranho: {texto}"));
    if let Some((a, b)) = texto.split_once('-') {
        return Ok((ip(a)?, ip(b)?));
    }
    let Some((rede, n)) = texto.split_once('/') else {
        return Ok((ip(texto)?, ip(texto)?));
    };
    let n: u32 = n.parse().map_err(|_| format!("faixa estranha: {texto}"))?;
    Ok(match ip(rede)? {
        IpAddr::V4(r) => {
            let resto = u32::MAX.checked_shr(n).unwrap_or(0);
            (IpAddr::V4((u32::from(r) & !resto).into()), IpAddr::V4((u32::from(r) | resto).into()))
        }
        IpAddr::V6(r) => {
            let resto = u128::MAX.checked_shr(n).unwrap_or(0);
            (IpAddr::V6((u128::from(r) & !resto).into()), IpAddr::V6((u128::from(r) | resto).into()))
        }
    })
}

// O bloqueio vale enquanto este valor existir.
pub struct Bloqueio(isize);

impl Drop for Bloqueio {
    fn drop(&mut self) {
        unsafe { FwpmEngineClose0(self.0) };
    }
}

// Corta a saída de cada executável para os destinos (None = qualquer um). O próprio computador (127.0.0.1) fica de fora.
pub fn bloquear(exes: &[String], destinos: Option<&[String]>) -> Result<Bloqueio, String> {
    let faixas = destinos.unwrap_or_default().iter().map(|d| faixa(d)).collect::<Result<Vec<_>, _>>()?;
    let nome = wide("Elefante: simulação sem internet");
    let nomes = || Nomes { nome: nome.as_ptr(), descricao: null() };
    let sem_dados = || Blob { tam: 0, dados: null_mut() };

    let sessao = Sessao { chave: Guid::default(), nomes: nomes(), flags: SESSAO_DINAMICA, espera_ms: 0, pid: 0, sid: null_mut(), usuario: null_mut(), kernel: 0 };
    let mut motor = 0;
    certo("abrir os filtros de rede", unsafe { FwpmEngineOpen0(null(), AUTENTICACAO_WINDOWS, null(), &sessao, &mut motor) })?;
    let bloqueio = Bloqueio(motor); // qualquer erro daqui em diante fecha a sessão e desfaz o que entrou
    let sub = Subcamada { chave: SUBCAMADA, nomes: nomes(), flags: 0, provedor: null_mut(), dados: sem_dados(), peso: u16::MAX };
    certo("criar o grupo de filtros", unsafe { FwpmSubLayerAdd0(motor, &sub, null()) })?;

    for (camada, v4) in [(SAIDA_V4, true), (SAIDA_V6, false)] {
        let da_familia: Vec<_> = faixas.iter().filter(|(de, _)| de.is_ipv4() == v4).collect();
        if destinos.is_some() && da_familia.is_empty() {
            continue; // sem condição de destino, o filtro cortaria todos os endereços desta família
        }
        let bytes: Vec<[[u8; 16]; 2]> = da_familia.iter().map(|(a, b)| [a, b].map(|ip| if let IpAddr::V6(x) = ip { x.octets() } else { [0; 16] })).collect();
        let valor = |ip: &IpAddr, b: &[u8; 16]| match ip {
            IpAddr::V4(x) => Valor { tipo: UINT32, v: u32::from(*x) as u64 },
            IpAddr::V6(_) => Valor { tipo: BYTES16, v: b.as_ptr() as u64 },
        };
        let intervalos: Vec<Faixa> = da_familia.iter().zip(&bytes).map(|((a, b), x)| Faixa { de: valor(a, &x[0]), ate: valor(b, &x[1]) }).collect();
        for exe in exes {
            let mut app: *mut Blob = null_mut();
            certo(exe, unsafe { FwpmGetAppIdFromFileName0(wide(exe).as_ptr(), &mut app) })?;
            let mut condicoes = vec![
                Condicao { campo: PROGRAMA, compara: IGUAL, valor: Valor { tipo: BLOB, v: app as u64 } },
                Condicao { campo: MARCAS, compara: SEM_A_MARCA, valor: Valor { tipo: UINT32, v: LOOPBACK } },
            ];
            // várias condições no mesmo campo valem como "ou"
            condicoes.extend(intervalos.iter().map(|f| Condicao { campo: DESTINO, compara: NA_FAIXA, valor: Valor { tipo: FAIXA, v: f as *const Faixa as u64 } }));
            let filtro = Filtro {
                chave: Guid::default(),
                nomes: nomes(),
                flags: DEFINITIVO,
                provedor: null_mut(),
                dados: sem_dados(),
                camada,
                subcamada: SUBCAMADA,
                peso: VAZIO,
                n: condicoes.len() as u32,
                condicoes: condicoes.as_ptr(),
                acao: Acao { tipo: BLOQUEAR, chave: Guid::default() },
                contexto: [0; 2],
                reservado: null_mut(),
                id: 0,
                peso_final: VAZIO,
            };
            let mut id = 0;
            let r = unsafe { FwpmFilterAdd0(motor, &filtro, null(), &mut id) };
            unsafe { FwpmFreeMemory0(&mut app) };
            certo(exe, r)?;
        }
    }
    Ok(bloqueio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destino_vira_primeiro_e_ultimo_endereco() {
        for (texto, de, ate) in [
            ("1.0.0.0-9.255.255.255", "1.0.0.0", "9.255.255.255"),
            ("10.0.0.98", "10.0.0.98", "10.0.0.98"),
            ("10.0.0.98/24", "10.0.0.0", "10.0.0.255"),
            ("10.0.0.98/32", "10.0.0.98", "10.0.0.98"),
            ("2000::/3", "2000::", "3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"),
            ("2001:db8::1", "2001:db8::1", "2001:db8::1"),
            ("2001:db8::1/128", "2001:db8::1", "2001:db8::1"),
        ] {
            assert_eq!(faixa(texto).unwrap(), (de.parse().unwrap(), ate.parse().unwrap()), "{texto}");
        }
        for ruim in ["", "Any", "10.0.0.0/x", "10.0.0.1-", "exemplo.com"] {
            assert!(faixa(ruim).is_err(), "{ruim}");
        }
    }
}
