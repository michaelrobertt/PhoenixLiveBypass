# PhoenixLiveBypass

Devolve o Go Live e a câmera no **Discord Phoenix** (o cliente novo do Discord, em Rust) para quem está no
Brasil. Só o Discord passa por um túnel WireGuard; o resto do computador continua na internet normal.

É um fork do [GoLiveBypass](https://github.com/bezumiya/GoLiveBypass), de **bezumiya** e colaboradores: a
interface gráfica para Windows, reescrita em Rust, com o mesmo visual em laranja.

**Feito para quem joga:** em Rust, usa cerca de **0,1% da CPU** com o túnel ligado, e o programa em si ocupa só
**7,5 MB de RAM**. O jogo fica com o resto do PC.

### [⬇ Baixar o instalador para Windows](https://github.com/michaelrobertt/PhoenixLiveBypass/releases/latest/download/PhoenixLiveBypass-Instalador.exe)

Um arquivo só, de 3 MB. Ele instala tudo o que o app precisa, inclusive o WireSock.

[Como instalar](#como-instalar) · [Desempenho](#leve-para-jogar) · [Compilar](#compilar) · [English](#english)

<p align="center">
  <img src="docs/prints/destaque.png" alt="PhoenixLiveBypass: cerca de 0,1% de CPU, 7,5 MB de RAM no programa em Rust e 11 MB de executável, ao lado da tela principal do app" width="100%">
</p>

> Projeto independente, sem vínculo com Discord, Proton ou WireSock. Contornar a restrição pode violar os
> Termos de Serviço do Discord. Use por sua conta e risco.

## Como instalar

1. **[Baixe o instalador](https://github.com/michaelrobertt/PhoenixLiveBypass/releases/latest/download/PhoenixLiveBypass-Instalador.exe)** e abra.
2. Se aparecer **"O Windows protegeu o computador"**, clique em **Mais informações** e depois em **Executar assim
   mesmo**. O aviso aparece porque o programa ainda não tem assinatura digital paga.
3. Clique em **Próximo** até o fim. O Windows pede permissão uma vez, para instalar o WireSock, que faz o túnel.
4. Com o app aberto, entre com uma conta [Proton VPN](https://account.proton.me/vpn/signup) (a grátis serve) ou
   importe um `.conf`.
5. Clique em **Ativar Bypass** e aceite o pedido do Windows. O Discord reinicia e o Go Live volta.

<p align="center">
  <img src="docs/prints/instalador.png" alt="Última tela do instalador, com as opções de executar o app e criar atalho" width="497">
</p>

Precisa de Windows 10 ou 11 de 64 bits (Intel ou AMD) e de internet durante a instalação.

**Já usa a versão 1.0.0?** Feche-a pela bandeja (botão direito no ícone, **Sair**) e rode o instalador. Sua conta e
suas configurações continuam. Se usa o GoLiveBypass, desligue-o antes de ativar: os dois usam o WireSock.

**Para remover:** Configurações do Windows → Aplicativos → PhoenixLiveBypass. O WireSock aparece separado na lista e
fica instalado, porque outro programa pode usá-lo.

## O que é

Um app de bandeja com um botão. Ele:

1. entra na sua conta Proton VPN (a grátis serve) ou usa um `.conf` de WireGuard seu;
2. mede os servidores e escolhe uma rota por ping e lotação;
3. liga um túnel que só vale para a pasta do Discord;
4. confere se a rota funciona e **só então** reinicia o Discord;
5. vigia a rota, avisa se ela cair e pode trocar sozinho.

## Leve para jogar

Boa parte de quem usa Go Live está jogando. Por isso o app foi escrito em **Rust**: ele roda como código nativo, sem
um navegador Electron embutido, e quase não disputa CPU com o jogo.

Consumo medido por 2 minutos, com o **túnel ligado** e a janela fechada na bandeja:

| Parte | CPU | RAM |
| --- | --- | --- |
| **PhoenixLiveBypass (Rust)** | **0,01%** | **7,5 MB** |
| WireSock, que faz o túnel | 0,05% | 11 MB |
| Janela (WebView2, do Windows) | 0,02% | 115 MB |
| **Tudo somado** | **cerca de 0,1%** | **134 MB** |

A maior parte da RAM é da janela, que usa o WebView2 do próprio Windows. A linha do app já inclui a checagem rápida da
rota, feita a cada 30 segundos.

<sub>Medido em um computador com Windows 10 e um Xeon E5-2680 v3 (24 threads). CPU é a
fatia do processador inteiro, e RAM é a memória privada de cada processo. Em um processador com menos threads, a
porcentagem tende a ser maior. Ainda falta medir durante uma transmissão, que aumenta o trabalho do
WireSock.</sub>

## Por que fizemos

Em agosto de 2026 a ANPD
[mandou o Discord suspender as transmissões ao vivo no Brasil](https://www.gov.br/anpd/pt-br/assuntos/noticias/em-medida-preventiva-anpd-determina-que-discord-suspenda-transmissoes-ao-vivo-no-brasil).
O GoLiveBypass nasceu como resposta a isso. Já o Phoenix é organizado de outro jeito no disco:

```text
%LOCALAPPDATA%\Discord\
  Discord.exe              iniciador
  app-<versão>\            cliente antigo (Electron)
  phoenix-<versão>\
    Discord.exe            cliente novo
    discord_media.exe      motor de mídia, em um programa separado
```

Queríamos um app pensado para essa estrutura desde o começo, e pequeno: o instalador tem 3 MB e o
executável, cerca de 11 MB.

Isto não é uma correção do original. Pelo código atual, o GoLiveBypass também põe a pasta do Discord no
túnel, e ele cobre mais casos: Linux e plugins. Se você precisa disso, use
o original.

## Prints

As imagens mostram a interface do app com dados de exemplo.

<p align="center">
  <img src="docs/prints/escuro.png" alt="Tela principal com o bypass ativo, ping da rota e botão Desativar Bypass" width="640">
</p>

| Tema claro | Configurações | Como funciona |
| --- | --- | --- |
| ![Tela principal no tema claro](docs/prints/claro.png) | ![Janela de configurações](docs/prints/config.png) | ![Janela que explica o túnel](docs/prints/ajuda.png) |

## Segurança

- O instalador é gerado e testado pelo [GitHub Actions](https://github.com/michaelrobertt/PhoenixLiveBypass/actions),
  a partir deste código. Para conferir o seu: `gh attestation verify PhoenixLiveBypass-Instalador.exe -R
  michaelrobertt/PhoenixLiveBypass`.
- O WireSock vem do site oficial e só é executado se for exatamente a versão 3.8.2.1 conhecida (SHA-256 fixo no código).
- A senha da Proton não é gravada. A sessão e o `.conf` importado ficam cifrados para o seu usuário do
  Windows (DPAPI).
- Só o processo que controla o WireSock roda como administrador. Ele recusa perfis com scripts ou sem o
  limite ao Discord.
- O perfil com a chave fica em disco enquanto o túnel está ligado e é apagado quando ele para.
- "Reportar bug" salva um arquivo no computador; nada é enviado.

## O que foi testado

- 41 testes automáticos, incluindo um contra a API da Proton e um que procura o Discord instalado.
- O instalador, em um Windows Server 2025 limpo: instalar clicando, abrir, atualizar com o app aberto e desinstalar
  ([teste](installer/testar.ps1)).
- Uso real em um computador: Windows 10, Discord Phoenix 2.0.101989 e WireSock 3.8.2.1.

Ainda **não** foram confirmados: login com CAPTCHA ou verificação em duas etapas, troca de rota durante uma
chamada, Windows 11 e contas do Windows sem permissão de administrador.

## Diferenças do GoLiveBypass

| | GoLiveBypass | PhoenixLiveBypass |
| --- | --- | --- |
| Sistemas da interface gráfica | Windows e Linux | Windows |
| Base | Electron, com auxiliar em Go | Rust (Tauri 2) |
| Escolha da rota | Ping e teste de velocidade | Ping e lotação |
| Atualização automática | Sim | Não |
| Relato de bug | Enviado ao projeto | Salvo no computador |

## Compilar

Precisa de Rust (MSVC) e, só para mexer na interface, de Node.

```powershell
cargo build --release
```

O resultado é `target\release\PhoenixLiveBypass.exe`. `ui/dist` já vem pronto; para refazê-lo, rode
`npm install` e `npm run build` dentro de `ui`. Para gerar o instalador, rode `npm install` em `ui` e depois
`ui\node_modules\.bin\tauri build` na raiz.

```powershell
cargo test
```

`cargo test -- --ignored --nocapture` roda também os testes que usam a rede e o Discord instalado.

## Como é feito

| Arquivo | Papel |
| --- | --- |
| `src/discord.rs` | Acha as instalações do Discord, fecha e reabre o cliente |
| `src/wireguard.rs` | Valida o `.conf` e gera o perfil que só vale para o Discord |
| `src/wiresock.rs` | Baixa, confere e instala o WireSock |
| `installer/` | Imagens, ganchos e teste do instalador |
| `src/tunnel.rs` | Processo elevado que mantém o WireSock, e a prova da rota |
| `src/proton.rs` | Login, sessão, certificado e catálogo do Proton VPN |
| `src/routes.rs` | Filtra, mede e ordena os servidores |
| `src/app.rs` | Ativar, desativar, trocar de rota e vigiar o túnel |
| `src/commands.rs` | Comandos que a interface chama |
| `ui/` | Interface do GoLiveBypass, em laranja |

O código foi escrito com o [Claude Code](https://claude.com/claude-code) em um debate de quatro papéis:
desenvolvedor, crítico, defensor e juiz. O registro está em [docs/DEBATE.md](docs/DEBATE.md).

## Créditos e licença

O visual, a ideia e boa parte do conhecimento sobre WireSock e Proton vêm do
[GoLiveBypass](https://github.com/bezumiya/GoLiveBypass) e de
[quem contribuiu com ele](https://github.com/bezumiya/GoLiveBypass/graphs/contributors). O histórico deles está
preservado neste repositório; em dezembro de 2026, os arquivos foram substituídos pela versão em Rust.

[GPL-3.0-or-later](LICENSE), a mesma licença do original.

## English

**PhoenixLiveBypass** restores Go Live and camera on **Discord Phoenix** (Discord's new Rust client) for users in
Brazil. It sends only Discord through a WireGuard tunnel and leaves everything else on the normal network.

It is a fork of [GoLiveBypass](https://github.com/bezumiya/GoLiveBypass): the Windows GUI rewritten in Rust
(Tauri 2), with the same layout in orange. [Download the installer](https://github.com/michaelrobertt/PhoenixLiveBypass/releases/latest/download/PhoenixLiveBypass-Instalador.exe): it also sets up
[WireSock Secure Connect](https://www.wiresock.net/). You need a Proton VPN account (free works) or your own WireGuard
`.conf`. With the tunnel on, everything together used about 0.1% CPU on a 24-thread PC; the Rust app itself
takes 7.5 MB of RAM, and the WebView2 window and WireSock add about 126 MB. Windows only; the interface is in Portuguese. The installer is unsigned, so SmartScreen may warn you: More info → Run anyway.

Bypassing the restriction may violate Discord's Terms of Service. Not affiliated with Discord, Proton or WireSock.
Licensed under GPL-3.0-or-later.
