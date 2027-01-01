<p align="center">
  <img src="src-tauri/icons/128x128.png" alt="Elefante" width="110">
</p>

<h1 align="center">Elefante</h1>

<p align="center">
  Ambiente local de desenvolvimento web para Windows — Apache ou Nginx, PHP, MariaDB e Mailpit num app leve, na bandeja do sistema.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/versão-1.3.1-ff6a13">
  <img src="https://img.shields.io/badge/Windows-x64-0078d4?logo=windows">
  <img src="https://img.shields.io/badge/Tauri-2-24c8db?logo=tauri">
  <img src="https://img.shields.io/badge/Rust-2021-dea584?logo=rust">
</p>

---

## ✨ O que ele faz

- **Sites automáticos** — cada pasta em `C:\elefante\www` vira `http://<pasta>.lvh.me`, sem precisar mexer no arquivo `hosts`. Cada site mostra o tipo do projeto (Laravel 12, Astro…) e avisa quando o PHP ativo não atende o que o `composer.json` pede. Se existir uma subpasta `public/`, ela vira a raiz do site; se ela não tiver página de entrada e existir `dist/index.html` (Astro, Vite), a raiz é o `dist/`.
- **Projeto em outra pasta** — para usar um projeto de fora da `www` sem mover nada, crie uma junção no Prompt de Comando: `mklink /J C:\elefante\www\loja D:\projetos\loja`. Ele vira `http://loja.lvh.me`. Para desfazer, `rmdir C:\elefante\www\loja` tira só a junção.
- **Apache e Nginx** — rodam juntos, cada um nas suas portas (padrão 80/443 e 8080/8443), ou só um deles. Mesmos sites e certificado. Qualquer PHP roda nos dois, do 5.6 ao 8.x: o TS (Thread Safe) pelo módulo do Apache, e o NTS (Non Thread Safe) pelo `php-cgi` (FastCGI), com um `php-cgi` para cada servidor.
- **PHP por site** — cada site pode rodar numa versão do PHP diferente da ativa, no Apache e no Nginx, pelo botão **PHP do site**. O terminal e os processos do projeto usam a mesma versão.
- **Proxy** — em **Sites → Novo proxy**, um endereço `.lvh.me` leva a um servidor de desenvolvimento (Vite, Next, Node), com o recarregar sozinho funcionando.
- **Compartilhar na internet** — com o ngrok instalado em Componentes, o botão de cada site abre um link público para ele. Qualquer pessoa com o link acessa, até você desligar.
- **Serviços e portas** — em Ajustes, cada serviço tem a sua porta, o endereço em que escuta e se sobe com **Iniciar ambiente**.
- **Redis** — opcional, baixado em Componentes (build do projeto redis-windows, conferida pelo sha256 publicado).
- **Memcached e PostgreSQL** — opcionais, baixados em Componentes. O backup, a cópia e as outras ferramentas de banco do app são só do MariaDB.
- **HTTPS local** — CA própria instalada no repositório do usuário (sem admin) e um certificado com todos os sites. Funciona no Chrome e no Edge.
- **Componentes com um clique** — Apache, Nginx, PHP, MariaDB, Composer, HeidiSQL e Mailpit baixados das fontes oficiais e conferidos antes de instalar.
- **Aviso de versão nova** — do Node, do Python e do MariaDB (na linha em uso) e do Apache, Nginx, Redis, Memcached e Mailpit (a versão que este Elefante oferece). A nova entra numa pasta ao lado da antiga, que continua na `bin`; se não iniciar, a anterior volta.
- **Xdebug com um clique** — liga e desliga pelo app ou pela bandeja (baixa a DLL certa do xdebug.org na primeira vez).
- **Troca de PHP pela janela** — versão ativa no Painel; em Ajustes, extensões, limites do `php.ini` e download de outras versões da lista oficial, com o sha256 conferido. Se o PHP reclamar da mudança, o `php.ini` volta como estava.
- **Correções do PHP com um clique** — ao abrir, o app confere se saiu uma correção do PHP em uso (ex.: 8.4.27 → 8.4.28, mesmo ramo e mesmo tipo TS/NTS) e mostra um aviso com **Atualizar agora**. A versão nova recebe o seu `php.ini` e as extensões extras (como o Xdebug); a anterior continua instalada para voltar pelo Painel. Se o download falhar, nada muda.
- **Novo projeto** — vazio, Laravel, Symfony, WordPress ou clonado do Git, já com a pasta, o banco, as dependências e o `.env` configurados.
- **Terminal** — o atalho do Painel e o botão de cada site abrem o terminal escolhido em Ajustes (Windows Terminal, PowerShell, cmd, Git Bash ou o Cmder de `bin\cmder`), já com o PHP, o Composer, o MariaDB e o Node ativos no PATH. Só aparecem os instalados.
- **Painel de processos** — `php artisan serve`, `npm run dev`, `queue:work`… liga e desliga por projeto, com log.
- **Bancos de dados** — criar, copiar e apagar por banco (apagar salva um backup antes), backup automático uma vez por dia, restaurar sempre como banco novo, importar `.sql` arrastando o arquivo, e trazer bancos de uma pasta de dados antiga (de outra instalação do MariaDB) sem alterar o original.
- **HeidiSQL já conectado** — o botão de cada banco abre o HeidiSQL direto no MariaDB deste PC, sem passar pela lista de sessões.
- **Adminer** — administra o banco pelo navegador, em `localhost/adminer`. Só abre neste PC, mesmo com o Apache ou o Nginx abertos na rede.
- **Voltar a um ponto** — um backup pode voltar por cima do próprio banco. O estado de agora é salvo antes, e volta sozinho se o backup não entrar inteiro.
- **Raio-X das consultas** — grava o que o site manda para o MariaDB e aponta as consultas repetidas e as que leem linhas demais. O arquivo da gravação é apagado no fim.
- **Comparar dois bancos** — monta o SQL que deixa as tabelas de um iguais às do outro. Só mostra: o que apagaria tabela ou coluna vem comentado, a troca de tipo que pode cortar dados vem com um aviso, e quem roda é você.
- **Logs ao vivo** — servidor web, PHP, MariaDB, Mailpit, processos e o `laravel.log` de cada projeto, com filtro, execução anterior e botão de limpar. Dá para registrar as consultas do MariaDB (só as lentas ou todas) sem instalar nada no projeto.
- **Aviso de queda** — se um serviço ou processo para sozinho, a janela abre com o aviso e o fim do log.
- **E-mails de teste** — Mailpit em `http://localhost:8025` (SMTP na porta `1025`; as duas mudam em Ajustes).
- **Bandeja do sistema** — menu com serviços, sites, troca de versão do PHP e opção de iniciar com o Windows.
- **Quem está na porta?** — mostra qual programa ocupa a 80/443/3306 e permite encerrá-lo.
- **Diagnóstico** — no Painel, confere portas, Visual C++, versões, `hosts`, PATH e certificado, e diz o que arrumar.
- **PATH do Windows** — põe as versões ativas (PHP, Composer, MariaDB, Node, Apache, Nginx) no PATH do usuário, pelo botão **Recarregar agora** (Ajustes) e pelo menu **Ferramentas**, ou sozinho ao abrir o Elefante e ao trocar de versão (Ajustes → *Manter as versões ativas no PATH do Windows*). Recarregar tira o que o Elefante pôs antes e as pastas apagadas da bin (ex.: um PHP removido à mão), e põe as versões ativas, num passo só. Fora disso não mexe em nada: o resto do seu PATH fica igual. Não precisa de admin.
- **Simular sem internet** — corta a rede do PHP, do Node ou do Python por um tempo, inteira, só a internet ou só um endereço, com um aviso no topo enquanto durar. Também há regras fixas por executável. Veja abaixo.
- **Pastas de outra instalação** — em Ajustes, a pasta bin e a pasta dos sites podem apontar para outra instalação organizada do mesmo jeito (`bin\<programa>\<versão>`). Na primeira execução o Elefante usa sempre as pastas dele, em `C:\elefante`.

Por padrão tudo escuta só em `127.0.0.1`: nada fica exposto para a rede, e o app não envia dados para nenhum servidor. Para testar no celular, mude o endereço de um serviço para `0.0.0.0` em **Ajustes → Serviços e portas**: o Painel mostra o IP deste PC na rede ao passar o mouse no serviço (os endereços `.lvh.me` só abrem no próprio PC).

## 💻 Requisitos

- Windows 10 ou 11, 64 bits.
- Cerca de 1 GB livre em `C:\` para os componentes (Apache, PHP, MariaDB…).
- Internet na instalação dos componentes. Depois, os sites funcionam sem internet (veja *Sites sem internet* abaixo).
- Não precisa de administrador para o uso normal. O Windows pede permissão só para confiar no HTTPS local, editar o arquivo `hosts` e criar regras no Firewall.

## 📥 Instalando (só usar, sem compilar)

1. Baixe o `Elefante_x.y.z_x64-setup.exe` na página de [Releases](https://github.com/Rick-Dev-Br/elefante/releases) e rode.
   O instalador não é assinado, então o Windows pode mostrar "O Windows protegeu o computador": clique em **Mais informações → Executar assim mesmo**.
2. Se o app avisar, instale o [Visual C++ 2015–2022 (x64)](https://aka.ms/vs/17/release/vc_redist.x64.exe) e reabra o Elefante.
3. Em **Preferências → Componentes**, instale **Apache** (ou Nginx), **PHP** e **MariaDB**. Composer, HeidiSQL e Mailpit são opcionais.
4. Clique em **Iniciar ambiente**.
5. Crie uma pasta em `C:\elefante\www` (ex.: `meusite`) e abra `http://meusite.lvh.me`.
6. Para usar HTTPS, clique em **Confiar no HTTPS** e confirme o aviso do Windows.

O MariaDB vem com o usuário `root` **sem senha** (só aceita conexões da própria máquina).

### Desinstalando

Pelo Windows, em **Configurações → Aplicativos → Elefante → Desinstalar**. O desinstalador pergunta se deve apagar os dados do app (`%APPDATA%\dev.elefante.app`: config, bancos, certificados e logs). As pastas `C:\elefante\www` (seus sites), `C:\elefante\bin` e `C:\elefante\backups` ficam; apague à mão se não precisar mais delas.

### Se algo não funcionar

- **Porta 80/443/3306 em uso** — o app mostra qual programa está usando e deixa encerrar. Ou mude a porta nas Preferências.
- **`*.lvh.me` não abre** — alguns roteadores bloqueiam domínios que apontam para `127.0.0.1`. Troque o DNS do Windows para `1.1.1.1` ou `8.8.8.8`.
- **Sites sem internet** — `*.lvh.me` depende de DNS externo. Em **Sites**, o botão **Abrir N sites sem internet** acrescenta no arquivo `hosts` os sites que faltam, com a marca `#elefante`, e pede permissão de administrador. As linhas de outros programas ficam como estão.
- **HTTPS no Firefox** — o Firefox usa o próprio repositório de certificados e não é coberto. Use Chrome ou Edge.

## 📦 Versões incluídas

| Componente | Versão  |
|------------|---------|
| Apache     | 2.4.66  |
| Nginx      | 1.28.0  |
| PHP        | 8.4.29 (TS) |
| MariaDB    | 10.6.28 |
| Xdebug     | 3.5.3   |
| HeidiSQL   | 12.21   |
| Mailpit    | 1.31.5  |
| Redis      | 8.10.3 (opcional) |
| Composer   | última estável |

## 🚀 Rodando o código-fonte

Pré-requisitos: [Node.js](https://nodejs.org), [Rust](https://rustup.rs) e os [pré-requisitos do Tauri para Windows](https://v2.tauri.app/start/prerequisites/) (Build Tools do Visual Studio com C++).

```bash
npm install
```

```bash
npm run dev
```

Para gerar o instalador (`.exe` NSIS em `src-tauri/target/release/bundle/nsis/`):

```bash
npm run build
```

Testes:

```bash
cd src-tauri && cargo test
```

O teste que cria regras de verdade no Firewall (e confere que só a versão bloqueada perde a internet) fica de fora do `cargo test` normal. Rode num terminal **como administrador**, com internet:

```bash
cd src-tauri && cargo test firewall_real -- --ignored
```

O teste do import de `.sql` também fica de fora: ele sobe um MariaDB descartável (pasta de dados nova no `%TEMP%`, porta livre) com o MariaDB de `C:\elefante\bin`. Não precisa de admin:

```bash
cd src-tauri && cargo test import_real -- --ignored
```

As ações por banco (copiar, apagar, restaurar, backup automático e registro de consultas) também têm um teste assim:

```bash
cd src-tauri && cargo test bancos_real -- --ignored
```

E os serviços (nome de site desconhecido recusado, pedidos simultâneos no `php-cgi`, MariaDB desligado direito depois de trocar a porta, Redis que guarda as últimas chaves ao parar, PHP lento no Apache, envio grande no Nginx e projeto novo que o Composer deixa pela metade), com o Apache, o Nginx, o PHP 8.4, o Redis e o MariaDB de `C:\elefante\bin` em portas livres. Rode com o Nginx do Elefante parado:

```bash
cd src-tauri && cargo test servico_real -- --ignored --test-threads=1
```

## ⚙️ Configuração

Na primeira execução é criado um `config.json` na pasta de dados do app (`%APPDATA%\dev.elefante.app`). Os principais campos:

| Campo        | Padrão             | Para quê                               |
|--------------|--------------------|----------------------------------------|
| `bin`        | `C:/elefante/bin`  | Onde ficam Apache, PHP, MariaDB…       |
| `www`        | `C:/elefante/www`  | Pasta dos sites                        |
| `domain`     | `lvh.me`           | Domínio dos sites (`*.lvh.me` → 127.0.0.1) |
| `http_port` / `https_port` | `80` / `443` | Portas do Apache                  |
| `nginx_http_port` / `nginx_https_port` | `8080` / `8443` | Portas do Nginx      |
| `mysql_port` | `3306`             | Porta do MariaDB                       |
| `redis_port` | `6379`             | Porta do Redis                         |
| `mailpit_smtp_port` / `mailpit_web_port` | `1025` / `8025` | Portas do Mailpit  |
| `iniciar`    | `["apache", "mysql", "mailpit"]` | Quem sobe com **Iniciar ambiente** |
| `escuta`     | `{}`               | Endereço por serviço: `127.0.0.1` (padrão) ou `0.0.0.0` (rede local) |
| `ssl`        | `true`             | Liga o HTTPS local                     |
| `auto_start` | `false`            | Inicia os serviços ao abrir o app      |
| `env_auto`   | `false`            | Trocar a versão ativa também atualiza o PATH do Windows |
| `backups`    | `C:/elefante/backups` | Pasta dos backups de banco          |
| `backup_auto` | `true`            | Um backup a cada 24 h com o MariaDB ligado; guarda os 5 últimos automáticos e, se o backup de um banco vier falhando, a última cópia dele |

Também dá pra mudar tudo isso pela tela de preferências. Bancos, certificados e logs também ficam nessa pasta. Os backups ficam fora dela de propósito: ao desinstalar, a opção de apagar os dados do app remove essa pasta inteira.

### Sua configuração do Apache, do Nginx e do MariaDB

O `httpd.conf` e o `nginx.conf` são refeitos a cada início. O que é seu vai nestes arquivos da pasta de dados do app, que o Elefante lê e nunca altera:

| Arquivo | Vale para |
|---|---|
| `apache/extra/*.conf` e `nginx/extra/*.conf` | o servidor todo |
| `apache/extra/sites/<pasta>.conf` e `nginx/extra/sites/<pasta>.conf` | só o site daquela pasta da `www` |
| `mysql/my.ini` | o MariaDB (a porta, a pasta de dados, o charset e o `max_allowed_packet` seguem os do Elefante) |

Na bandeja, **Minha configuração** (em Apache, Nginx e MariaDB) cria o arquivo e abre no Bloco de Notas. Depois de salvar, use **Recarregar sites**, ou pare e inicie o MariaDB. Se houver erro no arquivo do Apache ou do Nginx, o servidor ligado segue como estava e a mensagem mostra a linha.

Os sites não entregam `.env`, `.git`, `*.env`, logs (`.log`), bancos SQLite (`.sqlite`, `.sqlite3`) nem chaves (`.key`, `.pem`, `.pfx`, `.p12`, `.ppk`). Para liberar uma extensão num site, por exemplo `.log`, use o arquivo dele: `<FilesMatch "\.log$">`, `Require all granted` e `</FilesMatch>`, uma por linha, no Apache, ou `location ~ \.log$ { }` no Nginx.

## 🛡️ Bloqueio de rede (Firewall)

A tela **Bloqueio de rede** (ou bandeja → Ferramentas) tem dois jeitos.

**Simular sem internet:** marque quem fica sem (PHP e sites, Node.js, Python), o que bloquear e por quanto tempo.

- Entram todas as versões instaladas de quem você marcar: trocar a versão no meio não devolve a internet (uma versão baixada durante a simulação fica de fora). Com PHP TS, quem roda o PHP é o próprio Apache, então todos os sites dele ficam sem internet juntos.
- **Só a internet** deixa a rede local de fora (`10.x`, `172.16–31.x`, `192.168.x`, `100.64–127.x`): um banco ou servidor da sua rede continua respondendo. **Só um endereço** aceita IP, faixa (`10.0.0.0/24`) ou nome; o nome vira os IPs que ele tem naquela hora.
- O Windows pede administrador uma vez, ao ligar. O bloqueio acaba no fim do prazo, em **Liberar agora** ou ao fechar o Elefante. Se o PC desligar no meio, o bloqueio some junto.
- Usa filtros próprios do Elefante na WFP (Windows Filtering Platform), a camada abaixo do Firewall: funciona também com um antivírus que assume o firewall (testado com o Kaspersky Plus). O navegador e os outros programas continuam com internet.

**Regras fixas:** valem até você desligar. Escolha a ferramenta, a versão instalada (ativa ou não) e a direção: **Entrada**, **Saída** ou **Ambas** (duas regras independentes). Também dá pra informar qualquer `.exe` (personalizado).

- Cada regra fica presa ao **caminho do executável** escolhido. Trocar a versão ativa não move nada; se o `.exe` sumir, a regra avisa "executável não encontrado" e não é passada para outra versão.
- As regras ficam no próprio Firewall (sobrevivem a reinícios), no grupo **Elefante**. Regras de outros programas nunca são lidas nem alteradas.
- Com um antivírus no lugar do Firewall do Windows, as regras fixas ficam gravadas, mas **sem efeito**: a tela avisa quando é o caso.
- Criar, ativar, desativar, editar e remover pedem permissão de administrador (UAC). Listar não pede.
- O Firewall do Windows **não filtra `127.0.0.1`**: o bloqueio corta a rede/internet do programa, mas os sites locais continuam abrindo.

## 🗂️ Estrutura

```
elefante/
├── ui/                 # Interface (HTML puro)
└── src-tauri/
    ├── src/
    │   ├── main.rs        # Serviços, sites, config e comandos
    │   ├── apache.rs      # httpd.conf, vhosts e certificados
    │   ├── nginx.rs       # nginx.conf e php-cgi (junto ou no lugar do Apache)
    │   ├── xdebug.rs      # Liga/desliga o Xdebug
    │   ├── phpini.rs      # Versão ativa, extensões e limites do PHP
    │   ├── components.rs  # Download dos componentes e de outras versões do PHP
    │   ├── project.rs     # Novo projeto (Laravel, Symfony, WordPress, Git) e etiquetas dos sites
    │   ├── procs.rs       # Painel de processos
    │   ├── dbtools.rs     # Ações por banco, backups, importação e registro de consultas
    │   ├── menu.rs        # Menu da bandeja
    │   ├── envpath.rs     # PATH do Windows com as versões ativas
    │   ├── firewall.rs    # Simulação sem internet e bloqueio de rede por executável
    │   ├── wfp.rs         # Filtros de rede da simulação
    │   └── extras.rs      # Portas, VC++, autostart, logs, arquivo hosts
    └── tauri.conf.json
```

## 🔒 Segurança

- Todos os serviços escutam só em `127.0.0.1` até você mudar isso em **Ajustes → Serviços e portas**.
- Os componentes vêm só das fontes oficiais, e o arquivo baixado é conferido antes de instalar: pelo sha256 publicado (SHA512 no Python), ou pela assinatura digital do programa no ngrok. As exceções, que não têm hash publicado, são as DLLs do Xdebug e da extensão memcached.
- O app não coleta nem envia dados. As únicas conexões externas são os downloads dos componentes e as consultas de versão e de hash nos sites deles.
- O MariaDB sem senha é pensado para desenvolvimento local. Não exponha a porta 3306 na rede com o `root` sem senha.

Achou uma falha de segurança? Abra uma [issue](https://github.com/Rick-Dev-Br/elefante/issues) sem os detalhes da exploração e peça um contato.

## 👤 Autor

Desenvolvido por **[Rick-Dev-Br](https://github.com/Rick-Dev-Br)**.

## 🤝 Colaboradores

| Nome | GitHub | Contribuição |
|------|--------|--------------|
| Matheus Antunes Nandi | [@matheusantunesnandi](https://github.com/matheusantunesnandi) | Ideias e sugestões para o projeto |
