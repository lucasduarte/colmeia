# Colmeia

Gerenciador de perfis de navegador para Windows, em Rust e Tauri. Cada perfil é um navegador
isolado, com cookies, proxy, extensões e identidade próprios.

## Rodar

Requisitos: Rust (MSVC), Node 20.19 ou mais novo da linha 20, ou 22.12 em diante, e WebView2, que já vem no Windows 11.

```powershell
npm install
```

Desenvolvimento, com recarga da interface:

```powershell
npm run dev
```

Instalador, gerado em `target/release/bundle/nsis`. Desinstalar tira o programa e o registro de navegador, e mantém os
dados. Numa atualização, o app refaz o registro ao abrir:

```powershell
npm run build
```

## O que faz

| Área | Recursos |
| --- | --- |
| Motores | Detecta Chrome, Edge, Brave e Chromium; baixa o Firefox (Camoucat), versões do Chrome for Testing e um motor leve, sem janela, para tarefas; aceita outro executável baseado em Chromium |
| Perfis | Criação em lote ou por planilha; grupos, status, etiquetas, favoritos e filtros; cada um nasce com uma cor que nenhum outro tem e um avatar gerado, e dá para trocar os dois; lembretes; conta com senha e 2FA; senha por perfil; perfil descartável; conjuntos, que abrem vários perfis com um clique, cada janela no seu lugar; lixeira; cookies em JSON, Netscape e `nome=valor` |
| Abertura | Reabre as últimas abas; pasta de downloads própria; sem som, sem imagens ou sem janela; opções extras do navegador; bloqueio de anúncios |
| Proxy | HTTP e SOCKS5 com senha, WireGuard; importação em lista, teste, distribuição entre perfis; endereços que nunca usam proxy; link de troca de IP; aviso quando o país muda; consumo por perfil, site e dia |
| Identidade | Fuso, idioma e localização pelo proxy ou manuais; WebRTC; CPU, memória, WebGL, canvas, áudio e user agent; identidade aleatória, num perfil ou em vários |
| Janelas | Grade, cascata e pilha em um ou mais monitores; abrir endereço em todas; sincronizar mouse, teclado e abas, com pausa e atraso; digitar textos diferentes em cada janela; miniaturas por grupo ou todas as abas lado a lado, dentro do app; avisos não lidos; manter abas ativas fora da tela; modo eco, com limite de FPS por perfil ou por aba, à mão ou automático para quem não está na frente; esconder um perfil, vários ou todos, que somem da tela e da barra de tarefas e voltam pelo app |
| Jogos | As abas escolhidas aparecem dentro do app, sem as barras do navegador, com a divisão da tela à escolha |
| Som | Silencia um perfil ou uma aba, ou deixa só uma aba com som |
| Extensões | Chrome Web Store, loja do Firefox, `.crx`, `.xpi`, `.zip` ou pasta, cada uma com o seu ícone; para todos os perfis ou só os escolhidos, na própria lista |
| Automação | Gravador de roteiros e roteiros prontos; pausas entre os passos, uma a uma ou em todos; repetições, condições, planilhas de entrada e saída e código 2FA; agendamento; API HTTP local para Playwright, Puppeteer e Selenium; assistentes de IA pelo console, com a assinatura da pessoa, ou por servidor MCP |
| Windows | Busca rápida (Ctrl+K); páginas com Ctrl+1 a Ctrl+0; atalhos globais, com um que esconde tudo; bandeja; navegador padrão, com escolha do perfil por link |
| Línguas | O app e o instalador em inglês, que é o padrão, português, espanhol, francês, alemão, russo e chinês; a escolha fica em API e ajustes. O idioma que os sites veem é outro, o de cada perfil |
| Backup | Um arquivo cifrado com o app inteiro, manual ou automático; num app vazio, volta tudo como estava; num app em uso, soma ou substitui |

## Limites conhecidos

- **Firefox só pelo Camoucat**, um projeto aberto que adapta o Firefox. O da Mozilla se declara automatizado
  aos sites e não é aceito. O que muda em relação aos motores Chromium:
  - a interface é em inglês, a versão é beta e só avança quando o app avança;
  - fuso, idioma, localização e núcleos de CPU são trocados dentro do próprio navegador; memória, placa de vídeo, canvas e
    áudio não se ajustam por perfil, e um user agent de outro navegador é ignorado;
  - com **Manter abas ativas**, uma janela minimizada para de desenhar, embora som, rede e relógios continuem. Uma
    janela atrás das outras desenha normalmente;
  - Playwright e Puppeteer não se ligam a ele (`open` não devolve `ws`). O resto da API, os roteiros, o gravador,
    o sincronizador e o MCP funcionam;
  - algumas extensões da loja do Chrome são recusadas: o perfil abre sem elas e o app avisa.
- **Canvas, áudio, WebGL e memória são alterados por script** nos motores Chromium, não dentro deles. Isso diferencia
  os perfis entre si, mas um site dedicado a detectar alterações consegue percebê-las.
- **Com o processador no limite, uma aba que o navegador abre sozinho pode começar com a identidade do computador**: com
  Ctrl+clique, por uma extensão ou ao reabrir uma fechada, e só se o site responder em poucos milésimos de segundo. As abas
  que o app abre, os links comuns e a navegação não têm isso. Medido com todos os núcleos ocupados. Uma extensão que abre uma página toda vez que o navegador
  inicia pode ver a do computador mesmo sem isso, porque nasce antes de o app assumir as abas.
- **O fuso ainda pode falhar por alguns milésimos de segundo** nos motores Chromium, quando abas dividem um processo: as abertas
  uma pela outra no mesmo site, ou as que têm quadros iguais (anúncios, vídeos). Se a que está atrás fecha ou muda de site sozinha,
  a outra vê o fuso do computador até o app recolocar o do perfil (de 3 a 15 ms, medidos). Fechar ou navegar pelo app, ou na aba
  que já está na frente há uns dois segundos, não causa isso (até 0,2 ms, o que também pode ocorrer ao trocar de aba).
- **O sistema operacional é o real.** Dá para trocar o user agent, mas fontes e outros sinais
  continuam sendo de Windows.
- **Troca de motor leva só os cookies.** `localStorage` e o resto ficam na pasta do motor anterior.
- **Componentes com DOM próprio fechado ficam de fora** dos roteiros e do gravador. Quadros (`iframe`), inclusive de
  outros sites, e componentes abertos funcionam.
- **Manter abas ativas gasta processador.** Um jogo escondido passa a gastar o mesmo que na tela, em
  cada perfil. Dá para limitar a alguns sites e suspender na bateria ou com pouca memória. A opção não
  impede o computador de dormir, e dormindo tudo para.
- **O modo eco limita o que a página desenha por conta própria**, como jogos e painéis. Vídeos e animações feitas só com
  CSS seguem no ritmo deles, e no Firefox os jogos que desenham num worker também. O limite entra por script: um site
  dedicado a detectar alterações consegue percebê-lo. O limite de uma aba só dura enquanto ela estiver aberta.
- **Confira os seletores gravados** antes de rodar em muitos perfis: sites que mudam os nomes dos elementos a cada
  visita pedem ajuste.
- **Nenhum motor se declara automatizado aos sites**, com ou sem janela, e o app se recusa a abrir um navegador que se
  declare. Isso não o torna invisível: sem janela, a tela aparece como 800 × 600, e o motor leve não tem plugins nem
  placa de vídeo, o que um site atento percebe. Alguns pedem confirmação ou recusam.
  Um navegador de outra marca que você apontou, como Vivaldi ou Opera, aparece sem janela como Google Chrome, na versão
  do Chromium dele.
- **WireGuard só leva TCP**, que é o que as páginas usam. Um `[Peer]` por configuração. Perfis com a mesma
  configuração dividem o mesmo túnel.
- **Consumo é medido só com proxy ou WireGuard.** Os outros perfis saem pela conexão do computador, com o
  proxy do Windows se houver um.
- **Os endereços que nunca usam proxy veem o seu IP real**, em todos os perfis. Vale para o que o site carrega desses
  endereços, não para o que ele busca em outros. A lista fica na página Proxies e muda na hora, mesmo com perfis abertos.
- **Uma extensão que pode trocar o proxy** não entra sozinha nos perfis com proxy: só nos que você escolher um a um.
- **Um perfil novo do Brave baixa uns 40 MB sozinho**, e isso passa pelo proxy. **Poupar o proxy no Brave**, em API e
  ajustes, evita o download nos perfis com proxy e vem desligado. Em troca, ficam sem atualização as listas do
  bloqueador do Brave e as de segurança que vêm pelo mesmo caminho, como a de certificados revogados; o bloqueio de
  anúncios do app continua valendo. No Chrome, o app já desliga os 40 MB de modelos de sugestão. Edge e Firefox baixam
  1,5 MB ou menos.
- **O sincronizador mira no mesmo elemento** em cada janela, mesmo que ele esteja em outro lugar da página. Se a outra
  janela não tem o elemento, o clique vai para a mesma posição. Também se repetem os cliques nos botões do navegador
  (voltar, recarregar, traduzir), nas extensões, no balão delas e no menu do botão direito. O botão é achado pelo nome ou,
  em outra língua, pelo lugar; se não existe na outra janela, nada é clicado nela. Copiar, recortar e colar pelo menu
  ficam só na principal, e o texto colado chega às outras. Ficam de fora o menu de três pontos, a conta, os favoritos, a
  faixa de abas e, no Firefox, tudo menos voltar, avançar e recarregar. Uma aba aberta por um link e fechada na principal fecha
  sozinha nas outras em uns 10 segundos. Se for uma janela separada, como a de um login, ela fica, o app avisa, e
  **Igualar abas** a fecha.
- **Agendamentos precisam do app aberto.** Fechar a janela no X o deixa na bandeja, com tudo funcionando; para encerrar,
  use **Sair** no ícone ao lado do relógio. Dá para desligar isso em API e ajustes.
- **O motor leve não mostra janela** e não carrega extensões. Serve para roteiros,
  agendamentos e perfis em segundo plano. Só os logins vão e voltam; o resto dos dados fica separado.
- **O avatar, o nome e a cor aparecem no alto da janela do navegador**, ao lado dos botões de minimizar e fechar. É uma
  plaquinha do app por cima da janela, que os sites não veem e os cliques atravessam. Com muitas abas sobra só o avatar;
  sem lugar nenhum, ela some. Desliga em API e ajustes.
- **Um perfil escondido para de desenhar**, como uma janela minimizada, a menos que esteja em **Manter ativas**. O som
  continua; só **Esconder tudo** o corta. Fechado e aberto de novo, ele volta à vista.
- **O eco automático pode pedir uma recarga** nas páginas que já estavam abertas quando ele foi ligado.
- **Perfis locais só vêm de versões anteriores.** O app não lê mais os navegadores da pessoa, porque o antivírus tomava
  isso por roubo de senhas. Quem já tinha trazido um perfil continua com ele: a cópia abre no app, sempre no navegador de
  onde veio, sem sincronizar, e fica fora do backup.
- **No modo jogos, a segunda aba de um mesmo perfil** recarrega, porque ganha uma janela só dela. Com o app minimizado os
  jogos param de desenhar, a menos que o perfil esteja em **Manter ativas**.
- **Para silenciar abas, o app carrega uma extensão pequena**, a "Som da Colmeia", nos motores Chromium. Ela aparece
  entre as extensões do navegador só enquanto algo está mudo, e por um instante ao abrir um perfil com abas fixadas, que
  voltam fixadas (menos no Edge, que não as guarda).
- **Backups feitos antes da versão com conjuntos e motor leve não têm as configurações, os motores, o consumo nem os
  resultados.** Eles restauram o resto; faça um novo. Um backup feito com perfis abertos leva os logins, mas diz
  em quais algum arquivo em uso pode ter ficado de fora. Os automáticos trazem o nome do computador, e cada um só apaga os
  seus. Motores baixados não entram no arquivo: são baixados de novo.
  Também ficam de fora os perfis locais, planilhas e downloads guardados fora da pasta do app.

Passos, variáveis, seletores e planilhas dos roteiros estão em [docs/roteiros.md](docs/roteiros.md).
A comparação com outros apps e a ordem sugerida de melhorias estão em
[docs/comparacao-outros-apps.md](docs/comparacao-outros-apps.md); a do AdsPower, em
[docs/comparacao-adspower.md](docs/comparacao-adspower.md).

## Dados e segurança

Tudo fica em `%USERPROFILE%\Colmeia` (mude com a variável `COLMEIA_DADOS`):

| Caminho | Conteúdo |
| --- | --- |
| `colmeia.db` | Perfis, grupos, proxies, roteiros, agendamentos e ajustes |
| `profiles/<id>/data-<motor>` | Dados do navegador, uma pasta por família de motor |
| `profiles/<id>/cookies.bin` | Cópia dos cookies que acompanha trocas de motor e backups |
| `profiles/<id>/tabs.bin` | Últimas abas abertas |
| `profiles/<id>/downloads` | Downloads do perfil, se você não escolher outra pasta |
| `profiles/<id>/sealed.bin` | Dados de um perfil com senha, enquanto ele está fechado |
| `blocklists` | Listas de anúncios baixadas ou escolhidas |
| `extensions`, `engines` | Biblioteca de extensões e motores baixados |
| `backups`, `results` | Backups e resultados dos roteiros |
| `perfis-locais` | Cópias dos perfis locais trazidos por uma versão anterior, fora do backup |
| `som` | A extensão que silencia e fixa abas |
| `assistente`, `console.bin` | Pasta onde os assistentes abrem, e o que o `colmeia-console.exe` precisa para achar o app |

A pasta `profiles` pode ficar em outro lugar, como um segundo disco: **API e ajustes > Pasta dos perfis**. Não use uma
pasta sincronizada com a nuvem; para isso há o backup.

- Senhas das contas, chaves de 2FA, senhas, links de troca de IP e configurações WireGuard dos proxies,
  senha de backup, tokens, `cookies.bin` e `tabs.bin` são cifrados com a DPAPI e só abrem no mesmo
  usuário do Windows. Copiar a pasta para outro PC **não** leva os logins: use o
  backup.
- **Nada dos navegadores instalados entra nos perfis.** Só continuam as cópias trazidas por uma versão anterior, que
  aparecem marcadas como locais. O app usa só o programa, com uma pasta de dados
  própria por perfil. Ficam bloqueados a entrada automática do Edge na conta do Windows, a
  sincronização dele, a importação do histórico do Internet Explorer, o envio da conta do Windows às
  páginas de login da Microsoft e as extensões que outros programas registram no Windows. Por isso não
  dá para sincronizar um perfil do Edge com uma conta Microsoft. A exceção são políticas de empresa
  (`HKLM\Software\Policies`), que valem para o navegador inteiro e não podem ser ignoradas.
- **Senha por perfil.** Ao fechar, cookies, logins, histórico e downloads da pasta do perfil são cifrados
  com AES-256-GCM, com chave derivada da senha por Argon2id. Com o perfil aberto, os dados ficam em claro no
  disco. A senha **não pode ser recuperada**, e o backup leva os dados ainda cifrados por ela. A aba Conta não
  entra nessa proteção: ela usa só a DPAPI.
- Roteiros, agendamentos e assistentes não abrem um perfil com senha: abra antes pelo app. A API abre se
  receber a senha.
- O bloqueio de anúncios usa as listas da [HaGeZi](https://github.com/hagezi/dns-blocklists) (GPL-3.0). Elas
  não vêm com o app: são baixadas quando você clica em **Baixar lista** e renovadas a cada três dias. Num perfil sem
  proxy, o bloqueio segue o proxy do Windows, mas não um script de configuração: nesse caso o perfil abre sem ele, e o
  app avisa. Numa lista sua, regras que só escondem partes da página são ignoradas.
- O backup usa AES-256-GCM com chave derivada da senha por Argon2id. Sem a senha ele não abre.
- **Uma senha escrita dentro de um passo de roteiro não é cifrada:** fica em `colmeia.db` e aparece em `GET /scripts`.
  Use `{{senha}}`, da aba Conta, ou uma planilha. O gravador já faz essa troca.
- Planilhas de entrada são lidas do lugar onde estão e não entram no backup. As de saída ficam em
  `results`, sem cifra.
- Um perfil com proxy não abre se o proxy não responder. Se o proxy cair durante o uso, as conexões
  falham em vez de sair pelo IP real. O teste completo vale por 10 minutos: nesse tempo, abrir outro perfil confere só
  se o proxy responde, não a senha nem o país.
- Quem procura os nomes dos sites é o proxy. O DNS seguro do navegador fica desligado nesses perfis: ele não
  seria usado, mas o navegador o testa por fora do proxy. Nas chamadas de voz e vídeo (WebRTC), o navegador procuraria
  nomes por conta própria, e o app o impede. Com o WebRTC em **Normal**, essa procura volta a sair pelo seu computador.
- Para usar uma extensão de VPN num perfil com proxy, instale-a pela aba **Extensões** e marque-a no perfil. O navegador
  precisa achar o servidor dela, e só nesse perfil o app deixa a procura de nomes ligada. Instalada pela loja, por
  dentro do navegador, o app não sabe dela, e nenhum site abre com a VPN ligada.
- A transmissão para TVs e Chromecast fica desligada em todos os perfis, e o botão **Transmitir** não aparece: para
  achar esses aparelhos, o navegador perguntaria por eles na rede da sua casa, por fora do proxy.
- Ao desligar o Windows, sair da conta ou instalar por cima, o app fecha os navegadores e cifra os perfis com senha antes
  de sair, mas o Windows só espera um tempo. Se ele for encerrado à força, os navegadores fecham junto, e os dados de um
  perfil com senha que estava aberto ficam em claro no disco até a Colmeia abrir de novo.
- O Firefox é baixado do GitHub do projeto quando você clica em **Baixar Firefox**, e o app só o instala se o conteúdo
  for exatamente o que foi testado. Ele anota no registro do Windows (`HKCU\Software\Camoucat`) o caminho e os horários
  de abertura do programa, nada dos perfis. O app apaga essas anotações quando você remove o motor.
- Se o navegador se reiniciar sozinho, por um botão das opções dele, o app o fecha e avisa: ele voltaria sem a
  identidade do perfil. Abra o perfil de novo pela Colmeia.
- Enquanto um perfil está aberto, programas deste computador podem se conectar à porta de depuração
  dele. É assim que a automação funciona; não rode programas em que você não confia.

## API local

Ligue em **API e ajustes**. Todas as chamadas levam `Authorization: Bearer <token>`. Senhas de contas, chaves
de 2FA e senhas de proxies nunca saem por ela. O que apaga exige **Permitir apagar**, e perfis vão para a
lixeira.

| Método e caminho | Corpo | Resposta |
| --- | --- | --- |
| `GET /status` | | versão |
| `GET /profiles`, `GET /profiles/{id}` | | perfis |
| `POST /profiles` | `{"profile": {"name": "Loja"}, "count": 3}` | perfis criados |
| `PATCH /profiles/{id}` | só os campos que mudam, também dentro de `account` e `fingerprint`: `{"notes": "ok", "tags": ["br"], "account": {"username": "ana"}}` | perfil |
| `DELETE /profiles/{id}` | | vai para a lixeira |
| `POST /profiles/{id}/open` | opcional: `{"headless": true, "acceptCountry": true, "password": "…"}`; `acceptCountry` abre mesmo se o país do proxy mudou | `ws`, `debugPort` e `pid`; no Firefox, sem `ws` |
| `POST /profiles/{id}/close` | | |
| `POST /profiles/open`, `POST /profiles/close` | `{"profileIds": ["…"]}` | resultado de cada um |
| `POST /profiles/{id}/navigate` | `{"url": "site.com", "newTab": true}` | |
| `GET`, `POST /profiles/{id}/cookies` | `{"cookies": […]}`, ou o texto em qualquer formato aceito na tela | cookies |
| `GET`, `POST`, `DELETE` em `/groups`, `/statuses` e `/proxies` | | |
| `POST /proxies/{id}/check` | | IP e país |
| `GET /running` | | perfis abertos e suas abas |
| `POST /windows/arrange` | `{"mode": "grid", "columns": 0, "gap": 6, "monitors": []}` | janelas movidas |
| `POST /windows/hide` | `{"profileIds": ["…"], "hidden": true}`; sem perfis, esconde todos e corta o som | |
| `POST /proxies/{id}/change-ip` | | novo IP e país |
| `GET`, `POST`, `DELETE /sync`; `POST /sync/pause` | `{"master": "…", "followers": ["…"]}` | estado da sincronia |
| `GET /scripts` | | roteiros |
| `POST /scripts/{id}/run` | `{"profileIds": ["…"], "atOnce": 3, "closeAfter": true, "dataFile": "C:\\dados.xlsx", "dataMode": "all"}` | `runId` |
| `GET /runs`, `GET /runs/{id}`, `POST /runs/{id}/cancel` | | execuções e dados extraídos |
| `GET /usage?days=7` | | consumo por perfil, site e dia |

O `ws` devolvido por `open`, nos motores Chromium, serve para `chromium.connectOverCDP(ws)` no Playwright ou
`puppeteer.connect({ browserWSEndpoint: ws })` no Puppeteer.

**Avisar outro programa:** o endereço escolhido em API e ajustes recebe um `POST` quando um perfil abre ou
fecha, com `event`, `profileId`, `name`, `group`, `tags`, `debugPort` e `ws`.

## Assistentes de IA (MCP)

Tudo fica em **API e ajustes > Assistentes de IA**. Há três níveis: **só ver**, **ver e organizar** e **tudo**. Mandar um
perfil para a lixeira exige também **Permitir apagar**. O assistente lê as páginas abertas, e uma página mal-intencionada
pode tentar lhe dar ordens: use o nível mais baixo que resolva a tarefa.

- **No console, com a assinatura.** Para quem tem um plano (Claude, ChatGPT, Google ou GitHub Copilot) e não uma chave de
  API. **Abrir no console** inicia o programa oficial do assistente, instalado pela pessoa, já ligado aos perfis. O login
  é feito nele e o app não o vê. O Claude Code foi testado com o programa real; os outros seguem a documentação de cada
  um e foram testados só com programas de mentira.
- **Pelo arquivo de configuração.** Para o Claude Desktop e outros que iniciam um servidor por comando. Quem atende é o
  `colmeia-console.exe`, ao lado do app. O arquivo não leva o token.
- **Por comandos.** `colmeia-console.exe list_profiles open=true` serve a scripts e a qualquer assistente que use o
  terminal. Sem argumentos, ele lista os comandos liberados.
- **Pelo endereço.** `http://127.0.0.1:<porta>/mcp`, com um token próprio, diferente do da API.

O `colmeia-console.exe` encontra o app por `console.bin`, cifrado para o usuário do Windows, e os assistentes abrem na pasta
`assistente`, as duas na pasta de dados.

## Código

- `crates/core`: toda a lógica, sem dependência de interface.
- `src-tauri`: janela e comandos que ligam a interface ao núcleo.
- `ui`: interface em React.
- `crates/textos`: a macro `t!`, que traduz as mensagens do núcleo.

Os textos ficam no código em português, dentro de `t(…)`, `rich(…)` e `plural(…)` na interface, e de `t!`, `k!`, `bail!` e
`ensure!` no núcleo. A própria frase é a chave das outras línguas, em `ui/src/lang` e `crates/core/lang`: quem muda uma frase
muda a chave nos dois lados, e os testes apontam o que faltar ou sobrar.

```powershell
cargo test -p colmeia-core
```

As regras da interface que não dependem da tela têm testes próprios, que precisam do Node 22.18 ou mais novo:

```powershell
npm test -w ui
```

Os testes com navegadores de verdade abrem janelas e exigem Chrome, Edge e Brave instalados. Os do Firefox usam o
`camoucat.exe` apontado por `CAMOUCAT`; `MOTOR=firefox` repete nele os que servem para qualquer motor:

```powershell
$env:CAMOUCAT = "$HOME\Colmeia\engines\camoucat-159.0-beta.52\camoucat.exe"
```

Os do motor leve usam o `chrome-headless-shell.exe` apontado por `LEVE`.

```powershell
cargo test -p colmeia-core --test real --test recursos --test roteiros -- --ignored --test-threads=1
```

Há também testes em sites reais (UOL, GitHub, MDN, lojas e páginas de treino). Eles precisam de internet e podem falhar
quando um site muda. Rode só de vez em quando: repetidos, parecem robô, e a Wikipédia, que já fez parte deles, passou a
recusar o acesso:

```powershell
cargo test -p colmeia-core --test sites -- --ignored --test-threads=1
```
