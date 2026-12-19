# Debate técnico do PhoenixLiveBypass

Quatro papéis, em ordem: Desenvolvedor, Crítico, Defensor e Juiz. As linhas citadas são da versão 1.

## 1. Desenvolvedor: versão 1 e justificativas

- **Escopo é a pasta `%LOCALAPPDATA%\Discord\` inteira.** O Phoenix usa uma pasta por versão e um
  `discord_media.exe` separado. Listar executáveis quebraria na próxima atualização.
- **Tauri 2 com a interface original.** Reescrever o visual em outro kit não daria "mesmas visuais".
- **Worker elevado em vez de serviço.** O WireSock precisa de administrador, a interface e o Discord não.
  Um Job do Windows garante que nada fica órfão.
- **Prova antes de fechar o Discord.** Uma cópia do exe roda dentro do túnel e confere IP, país e acesso ao
  Discord. Se falhar, o Discord continua como estava.
- **Saneamento por lista positiva.** O WireSock roda elevado, então só diretivas conhecidas passam.
- **Uma chave por conta Proton**, para não ocupar uma vaga de dispositivo a cada medição.

## 2. Crítico

| ID | Severidade | Ponto | Alternativa |
| --- | --- | --- | --- |
| C1 | Alta | "Iniciar com o Windows" não religa o bypass: nada guarda a intenção e nenhum caminho de boot ativa (`main.rs:45,64-73`, `Settings`). O original grava `bypassEnabled` e restaura | Gravar `bypass_enabled`; no boot oculto, ativar em uma thread. Custo: um UAC por logon, ou no mínimo um aviso |
| C2 | Alta | A queda do túnel só aparece em `#protonFeedback`, invisível com a janela na bandeja ou no modo `.conf`. Rota morta com WireSock vivo só gera reação em modo Proton com troca automática (`app.rs:318-326,355-380`) | Aviso único: bandeja, notificação e elemento fora dos painéis; alertar em 3 falhas em qualquer modo, uma vez por transição |
| C3 | Alta | `probe_ok` compara com o IP medido na ativação. Se o IP de casa mudar, ou se ele não foi medido, um Discord fora do túnel é aprovado (`tunnel.rs:522`, `app.rs:353`) | Medir dentro e fora agora e reutilizar `judge`; `outside == None` é "desconhecido" |
| C4 | Média-alta | "Sair" desliga o túnel e deixa o Discord aberto com conexões velhas; `shutdown` não espera `busy` e pode sair no meio da ativação (`main.rs:85`, `app.rs:206`) | Esperar `busy` com prazo e usar `stop_tunnel(true)` |
| C5 | Média-alta | Rota escolhida à mão é trocada na próxima abertura: `select` não grava a preferência manual (`app.rs:278`, `commands.rs:390`) | Gravar `route_preference = "manual"` em `select` |
| C6 | Média | Com o bypass ativo, o núcleo recusa trocar de modo ou de cliente, mas a tela troca e engole o erro (`main.ts:904`, `main.ts:128`) | Só mudar a tela depois da confirmação; mostrar o erro |
| C7 | Média | Um `?` depois de `Tunnel::start` deixa o túnel ligado sem dono (`app.rs:165,170`) | `impl Drop for Tunnel` |
| C8 | Média | Certificado em cache nunca é revalidado; `renew` é parâmetro morto. Remover o dispositivo no painel da Proton quebra todas as rotas sem explicação (`proton.rs:427`) | Se todos os candidatos ficarem mudos, renovar e tentar uma vez; mensagem que diga o que fazer |
| C9 | Média | O worker aceita qualquer escopo com `\`, até `\` sozinho, e valida o arquivo por handle mas resolve o caminho por nome (`tunnel.rs:327,399`, `wireguard.rs:101`) | Fixar os escopos na linha de comando aprovada no UAC; `GetFinalPathNameByHandleW` |
| C10 | Média | Otimizar reinicia o túnel mesmo se a melhor rota já é a atual; a volta após falha não é verificada; `cancel` só vale na medição (`app.rs:257-305`) | Retorno antecipado, verificar a volta, checar `cancel` entre candidatos |
| C11 | Média | O cliente é redescoberto a cada operação; com dois Discords, a troca automática pode mudar o alvo (`app.rs:198,292`) | Guardar `Install` junto do túnel |
| C12 | Média-baixa | Cada abertura baixa o catálogo e mede tudo duas vezes (`main.ts:1539`, `commands.rs:564`) | Reaproveitar medição recente |
| C13 | Baixa-média | No primeiro login, a medição cobre a pergunta "Automática ou Manual" (`commands.rs:392`, `main.ts:1321`) | `if (routePromptPending) return` |
| C14 | Baixa | A versão do WireSock não é conferida; o original exige 3.8.2.1 (`tunnel.rs:90`) | Ler a versão, escolher a maior e avisar |

Dúvida em aberto: a versão 1 envia o token de CAPTCHA também em `/auth/info`; o original, só em `/auth`.

Tentou derrubar e não conseguiu: isolamento da janela de CAPTCHA, contrato interface/comandos, deadlocks,
processos órfãos, `AllowedApps` fora de `[Peer]`, escopo do Phoenix, SRP e sessão.

## 3. Defensor

| ID | Posição | Argumento | Correção preferida |
| --- | --- | --- | --- |
| C1 | Admite | Uma única tentativa no boot; se a permissão for negada, avisar e não insistir. Tarefa agendada elevada seria pior, porque o exe fica em pasta gravável. A janela oculta também carrega a tela, que mede rotas e ocupa `busy` | Esperar internet e `busy`. "Desativar" e "Restaurar internet" zeram a intenção; "Sair" preserva |
| C2 | Admite | Três falhas sem internet não são rota morta; `failover` já checa isso. Nada de janela modal, que rouba o foco em jogo | Notificação, dica da bandeja e elemento fora dos painéis |
| C3 | Em parte | O furo existe, mas `judge` com o `before` antigo acusaria "pegou o computador inteiro" após troca de IP. O mesmo defeito já existe em `adopt`, que usa o `direct` da ativação | `probe_ok` também reprova saída BR; medir a saída direta antes de cada troca |
| C4 | Em parte | Não sobra túnel órfão. `shutdown` também serve "Restaurar internet", onde reabrir o Discord antes do reparo seria errado | Separar os caminhos; "Sair" espera `busy` por uns 10 s |
| C5 | Admite | A tela marca "manual" só em memória | Gravar depois de `adopt` dar certo |
| C6 | Admite | Durante "conectando" o núcleo também aceita a troca, e não deveria | Mostrar o erro, manter a tela, recusar também conectando |
| C7 | Em parte | `Drop` espera mais 10 s após `stop()`, e um `Arc` antigo apagaria perfis de um túnel novo. Lacuna vizinha: quando o túnel morre sozinho, o perfil com a chave fica em disco (`app.rs:320`) | Laço em função com um único `stop()` em qualquer erro; `stop()` também na morte |
| C8 | Em parte | Sair e entrar de novo já cria outra chave. `Renew` pode falhar para certificado apagado | Renovar só com sonda muda e internet boa, uma vez; repetir sem `Renew`; mensagem clara |
| C9 | Em parte | Caminho por nome: válido. Escopo fixo no UAC quebraria a troca de slot com dois Discords | Caminho pelo handle; exigir caminho absoluto com profundidade mínima |
| C10 | Em parte | Retorno antecipado só se a rota atual passar na sonda. Verificar a volta é exagero, `watch` já sonda | Retorno com sonda; `cancel` entre candidatos |
| C11 | Em parte | Só com duas instalações | Guardar `Install` com o túnel |
| C12 | Em parte | A segunda medição existe | Reaproveitar por cerca de 60 s; limpar ao mudar "evitar México" |
| C13 | Admite | A abertura já consulta a pergunta pendente; o login não | `if (!routePromptPending)` |
| C14 | Em parte | A instalada aqui é exatamente 3.8.2.1 | Avisar, não bloquear |
| CAPTCHA | Admite por prudência | Se o token for de uso único, `/auth/info` pode gastá-lo | Token só no pedido que devolveu 9001 |

Não faria: medir fora a cada 30 s, `judge` com `before` antigo, escopo fixo no UAC sem C11, verificar a volta,
bloquear por versão do WireSock.

## 4. Juiz

**Veredito:** arquitetura da versão 1 aprovada; correções exigidas antes da entrega. O Crítico acertou quase
todos os defeitos e o Defensor, a maioria dos remédios.

| Ponto | Vencedor | Motivo |
| --- | --- | --- |
| C1, C2, C4, C9, CAPTCHA | Síntese | O defeito é real, mas o remédio do Crítico criava outro problema |
| C3, C7, C8, C10, C12, C14 | Defensor | Correção mais simples e sem falso diagnóstico |
| C5, C11 | Crítico | Reproduzível, inclusive com um só Discord (cliente portátil) |
| C6 | Crítico e Defensor | A tela engole o erro, e "conectando" também precisa recusar |
| C13 | Consenso | O login ignora a pergunta pendente |

Falhas que os dois deixaram passar:

| ID | Severidade | Falha |
| --- | --- | --- |
| J1 | Alta | Abrir o app de novo com o pedido de administrador pendente apagava o perfil do túnel |
| J2 | Alta | Com o worker morto, trocar de rota devolvia sucesso |
| J3 | Alta | Um 429 ou 5xx do Discord contava como rota morta e derrubava a chamada |
| J4 | Média-alta | Depois de reabrir o app, não havia rota reserva |
| J5 | Média | Um reinício que falhasse apagaria a intenção de ficar ligado |
| J6 | Média | Sem janela dona, o pedido de administrador pode só piscar na barra |
| J7 | Baixa-média | "Restaurar internet" mexia na rede com outro WireSock ativo |

## 5. Desenvolvedor: versão final

Aplicados: C1 a C14, CAPTCHA e J1 a J7, na forma decidida pelo Juiz.

Cobertos por teste automático: J1, J2, C3, C5, C9 (escopo), C12 (validade), C14 (versão), CAPTCHA, a espera
crescente da vigilância e o perdão quando a internet ou o Discord estão fora.

Aplicados mas **sem** teste automático, porque dependem de um túnel real: C1 (religar no boot), C4 ("Sair"),
C7 (um único `stop`), C8 (renovação), C9 (caminho pelo handle contra troca), C10, C11, J4, J5, J6 e J7. C2,
C6 e C13 ficam na interface; só a faixa de aviso foi conferida na tela.

Só um teste real confirma: Go Live e câmera com outra pessoa assistindo, escopo por pasta com o
`discord_media.exe`, login Proton com CAPTCHA e 2FA, troca de rota em chamada e o boot com o Windows.

## 6. Depois do debate

- O app foi usado em um computador real e o bypass funcionou.
- Rodar o código do GoLiveBypass contra a pasta real do Discord mostrou que ele também põe a pasta raiz no
  túnel. A premissa inicial, de que ele não cobria o Phoenix oficial, estava errada.
