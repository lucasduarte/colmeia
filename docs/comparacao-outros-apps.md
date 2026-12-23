# Colmeia e os outros apps: o que ainda não temos

Pesquisa feita em 21/12/2026 em 17 apps, quase toda nos sites e manuais oficiais. Complementa a
[comparação com o AdsPower](comparacao-adspower.md): o que já estava anotado lá só aparece aqui quando
a pesquisa mudou a prioridade. O que tem ✔ foi feito depois da pesquisa.

Os recursos são os que os próprios fabricantes descrevem; nenhum app foi instalado nem testado. O
esforço é uma estimativa.

## Novidades que funcionam sem servidor

### Dia a dia

| Recurso | Quem tem | Na Colmeia hoje | Esforço |
| --- | --- | --- | --- |
| **Status do perfil** com nome e cor (ativo, aquecendo, bloqueado), etiquetas, favoritos e filtros na lista | Donut, Dolphin, Octo, Multilogin | ✔ Tudo, com filtros e em lote | Pequeno |
| **Colar digitando:** o texto copiado entra tecla por tecla, por atalho ou menu | Dolphin, Incogniton, Octo | ✔ Ctrl+Alt+V, configurável | Pequeno |
| **Perfil descartável:** apaga tudo ao fechar | Donut, Octo | ✔ Apaga os dados ou o perfil inteiro ao fechar | Pequeno |
| **Contador de não lidas** por app | Wavebox | ✔ Pelo número no título das abas | Pequeno |
| **Downloads separados por perfil** | CloakBrowser Manager | ✔ Uma pasta por perfil, ou a que você escolher | Pequeno |
| **Opções de abertura por perfil**, como abrir sem som | Octo, CloakBrowser Manager | ✔ Sem som, sem imagens, sem janela e opções extras | Pequeno |
| **Lembretes por perfil**, com data e aviso | Octo | ✔ Com repetição e adiar | Pequeno |
| **Busca rápida de ações (Ctrl+K)** e atalhos | Donut, Octo | ✔ | Pequeno |
| **Navegador padrão:** ao clicar num link em outro programa, escolher o perfil que abre | Donut | ✔ Pergunta o perfil ou segue a regra do site | Médio |
| **Senha por perfil**, com os dados cifrados no disco | Donut, Octo | ✔ Cifra os dados quando o perfil fecha | Médio |

### Automação

| Recurso | Quem tem | Na Colmeia hoje | Esforço |
| --- | --- | --- | --- |
| **Gravar ações e gerar o roteiro**, editável depois | Hidemyacc, Donut | ✔ Também dentro de `iframe` | Médio |
| **Roteiros prontos** para copiar e adaptar | Nstbrowser, BitBrowser | ✔ Sete modelos | Pequeno |
| **Servidor MCP:** Claude, Cursor e outros comandam o app | Dolphin, GoLogin, MoreLogin, MultiZen, Donut | ✔ 19 ferramentas, três níveis de acesso | Médio |
| **Pedir a tarefa em texto** e a IA executar | GoLogin, MoreLogin | ✔ Pelo MCP, com o assistente que você já usa | Vem com o MCP |
| **Chamar um endereço quando o perfil abre** | Donut | ✔ E quando fecha | Pequeno |

O MCP estava em quinto na ordem anterior. Subiu porque aparece em pelo menos cinco dos apps lidos. O Dolphin traz
uma boa ideia de segurança: três níveis de acesso (só ler, ler e alterar, tudo), e apagar exige uma
permissão à parte, desligada de início.

### Janelas e abas ativas

| Recurso | Quem tem | Na Colmeia hoje | Esforço |
| --- | --- | --- | --- |
| **Pausar o sincronizador**, tirar um perfil e devolvê-lo sem recomeçar; aviso de quem saiu do passo | Donut | ✔ E iguala as abas | Pequeno |
| **Regras por endereço** para o que dorme e o que fica ativo | Wavebox | ✔ | Pequeno |
| **Economia automática** com pouca memória ou bateria | Wavebox | ✔ Bateria e memória, configuráveis | Pequeno |

### Rede

| Recurso | Quem tem | Na Colmeia hoje | Esforço |
| --- | --- | --- | --- |
| **Consumo por perfil e por site**, ao vivo e no histórico | Donut | ✔ Com proxy ou WireGuard | Pequeno |
| **Não carregar imagens** (ou só as maiores que um limite) para poupar proxy pago | Octo | ✔ Todas; sem limite por tamanho | Pequeno |
| **Listas de bloqueio** de anúncios e rastreadores, com exceções | Donut | ✔ Três níveis, lista própria e exceções | Médio |
| **VPN por perfil** (WireGuard e outras) | Donut, Octo | ✔ WireGuard, sem instalar nada no Windows | Grande |

O bloqueio vale também para perfis sem proxy; a medição de consumo, não.

## O que não recomendo

- **Importar sozinho os perfis do Chrome, Edge ou de outro app do computador** (Donut, Dolphin, Hidemyacc).
  Contraria a regra de que nada da máquina entra nos perfis. Existiu um caminho escolhido à mão, o **Plugar
  local**, retirado em 23/12/2026: o antivírus tomava a leitura dos perfis por roubo de senhas.
- **Celular na nuvem, navegador na nuvem, equipe e sincronização** (Multilogin, GoLogin, MoreLogin,
  Incogniton). Exigem servidor e mensalidade.
- **Loja de proxies** (Octo, Incogniton, Hidemyacc). É revenda, não recurso.

## O mais parecido: Donut Browser

Também é feito em Rust com Tauri 2 e React, e tem código aberto. É a melhor referência para acompanhar.

- A licença é AGPL-3.0. As ideias podem ser aproveitadas; copiar o código obrigaria a distribuir a
  Colmeia sob a mesma licença.
- O motor é o Wayfern, um Chromium próprio e fechado.
- São pagos lá: sincronizador, abrir perfis pela API, MCP, roteiros gravados e agendados. Na Colmeia, o
  sincronizador, a API, o MCP e os roteiros gravados e agendados funcionam sem plano.

## Onde a Colmeia já está à frente

- **Lixeira sem prazo.** No Dolphin são 48 horas; no Donut, 30 dias.
- **Levar perfis para outro computador.** O Octo cobra por exportação e deixa as extensões de fora. Aqui,
  o backup dos perfis selecionados sai num arquivo cifrado, sem custo.
- **Miniaturas ao vivo de todos os perfis abertos** e **abas mantidas ativas em segundo plano.** Não
  encontrei nenhum dos dois nas páginas lidas.

## Ordem sugerida

Junta esta pesquisa com o que restava da comparação com o AdsPower. **Tudo feito.** O Firefox baixa
178 MB e ocupa 400 MB: o app deixa de fora as fontes do pacote oficial, que tem 1,75 GB instalado.

1. **Pacote do dia a dia:** status, etiquetas e favoritos com filtros; colar digitando; perfil
   descartável; downloads por perfil; abrir sem som; contador de não lidas.
2. **Gravador de roteiros**, com alguns roteiros prontos.
3. **API completa e MCP local**, com os três níveis de acesso.
4. **Sincronizador:** texto por janela, atrasos, atalhos, pausar e tirar um perfil.
5. **Criar perfis por planilha.**
6. **Economia de proxy:** consumo, imagens e listas de bloqueio.
7. **Projetos maiores:** senha por perfil, WireGuard e Firefox por meio do Camoufox.

## Fontes e limites

Páginas oficiais lidas em 21/12/2026:

- Donut Browser: [código](https://github.com/donutbrowser/donutbrowser),
  [manual](https://donutbrowser.com/docs), [perfis](https://donutbrowser.com/docs/profiles),
  [perfis privados](https://donutbrowser.com/docs/private-profiles),
  [roteiros](https://donutbrowser.com/docs/agent), [sincronizador](https://donutbrowser.com/docs/synchronizer),
  [proxies](https://donutbrowser.com/docs/proxies), [MCP](https://donutbrowser.com/docs/mcp)
- Octo Browser: [ajustes do perfil](https://docs.octobrowser.net/en/profiles/browser-profile-settings/),
  [edição e lembretes](https://docs.octobrowser.net/en/profiles/edit-profiles/),
  [lista](https://docs.octobrowser.net/en/profiles/profiles-page/),
  [atalhos](https://docs.octobrowser.net/en/profiles/hot-keys/),
  [exportação](https://docs.octobrowser.net/en/profiles/export-import-octo-browser-profile/),
  [perfil de uso único](https://docs.octobrowser.net/en/api/one-time-profile/),
  [versão 2.9](https://blog.octobrowser.net/octo-browser-2-9-reducing-traffic-usage)
- Dolphin{anty}: [site](https://dolphin-anty.com/),
  [colagem e robô de cookies](https://dolphin-anty.com/blog/en/smart-paste-and-cookie-robot-in-dolphin-anty/),
  [status e etiquetas](https://docs.dolphin-anty.com/en/working-with-profiles/creating-statuses-tags-notes-in-dolphin-anty.md),
  [MCP](https://docs.dolphin-anty.com/en/api/dolphin-mcp.md)
- Multilogin: [notas de versão](https://multilogin.com/release-notes/),
  [nova interface](https://multilogin.com/blog/multilogin-x-redesign-antidetect-browser-update/)
- GoLogin: [recursos](https://gologin.com/features/), [assistente](https://gologin.com/assistant-ai/),
  [MCP](https://gologin.com/mcp/)
- MoreLogin: [site](https://www.morelogin.com/), [automação com IA](https://www.morelogin.com/ai-automation)
- Incogniton: [recursos](https://incogniton.com/features/),
  [colar digitando](https://incogniton.com/features/paste-as-human-typing/)
- Hidemyacc: [manual](https://docs.hidemyacc.com/),
  [gravação](https://docs.hidemyacc.com/6.4.-record-real-action.md)
- Nstbrowser: [roteiros prontos](https://docs.nstbrowser.io/guide/rpa/marketplace.html)
- BitBrowser: [RPA](https://www.bitbrowser.net/rpa)
- CloakBrowser Manager: [código](https://github.com/CloakHQ/CloakBrowser-Manager)
- MultiZen: [código](https://github.com/multizenteam/multizen-browser)
- Wavebox: [recursos](https://wavebox.io/features/), [abas adormecidas](https://hub.wavebox.io/sleep-performance/)

Também foram consultados, sem acrescentar nada à lista: Undetectable (a página de recursos não abriu e a
inicial veio cortada), Kameleo (voltado a programadores), Ghost Browser (várias contas em abas da mesma
janela, outro modelo) e ShardBrowser (só uma cópia no SourceForge).
Não foram lidos os manuais completos do MoreLogin, do BitBrowser e do GoLogin; eles podem ter recursos
que não aparecem aqui.
