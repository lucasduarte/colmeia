# Colmeia e AdsPower: o que falta e o que melhorar

Comparação feita em 21/12/2026 com a documentação pública do AdsPower. Páginas lidas: sincronizador,
criação de perfis e em lote, modelos, lixeira, cache, robô de cookies, proxies, extensões, membros,
registros, ajustes globais, RPA e parte da API local. Não foram abertos os guias de ações de teclado
e página do RPA, o marketplace, o navegador em nuvem nem a maioria das páginas individuais da API.
O que foi feito depois da comparação está marcado com ✔.

## Lacunas, por prioridade

### 1. Maior ganho para quem já usa o app

| Recurso no AdsPower | Na Colmeia hoje | Esforço |
| --- | --- | --- |
| **RPA com lógica:** repetir (vezes, elementos, dados, enquanto), se/senão, parar ou pular em erro, tempo limite, chamar outro processo | ✔ Tudo isso, mais "sair da repetição" e "pular volta" | Feito |
| **RPA com dados:** ler Excel e TXT por perfil, salvar em Excel e TXT, extrair por regex, código 2FA | ✔ Lê Excel, ODS, CSV e TXT; salva em Excel; regex; 2FA | Feito |
| **RPA agendado:** uma vez, diário, semanal, mensal ou a cada N minutos | ✔ Uma vez, dias da semana, mensal ou a cada N minutos | Feito |
| **Reabrir as últimas abas** | ✔ Reabre todas, com opção de desligar por perfil | Feito |
| **Criar em lote por Excel ou TXT**, com cookies, conta, proxy e anotações | ✔ Excel, ODS, CSV e TXT, com prévia antes de criar | Feito |
| **Cookies em Netscape e `nome=valor`** | ✔ Importa os três; exporta JSON e Netscape | Feito |

### 2. Sincronizador e proxy

| Recurso no AdsPower | Na Colmeia hoje | Esforço |
| --- | --- | --- |
| Texto diferente por janela, em ordem ou sorteado; número aleatório por janela | ✔ Os quatro modos | Feito |
| Atraso entre cliques e entre teclas | ✔ Sorteado num intervalo, por janela | Feito |
| Ligar e desligar por tipo (digitar, clicar, rolar, mover) e atalhos de teclado | ✔ Cliques, rolagem, teclado, endereços e abas; atalhos configuráveis | Feito |
| Igualar abas, fechar as outras, fechar as vazias | ✔ Iguala e fecha as outras; falta fechar só as vazias | Feito |
| Link de troca de IP (proxy móvel) | ✔ Botão, API e confirmação se houver perfil aberto | Feito |
| Bloquear a abertura se o país do proxy mudou | ✔ Pergunta antes de abrir; roteiros param nesse perfil | Feito |
| Proxy SSH e IPv6 com senha em lista | HTTP e SOCKS5; IPv6 só no formato `usuario:senha@[ip]:porta` | Médio |

### 3. Identidade

| Recurso no AdsPower | Na Colmeia hoje | Esforço |
| --- | --- | --- |
| Motor Firefox próprio (FlowerBrowser) | ✔ Firefox pelo Camoucat, baixado pelo app | Feito |
| Alterações feitas dentro do motor (SunBrowser) | CPU, fuso, idioma e localização pelo navegador; nos motores Chromium, canvas, áudio, WebGL e memória por script | Grande |
| Android, iOS, macOS e Linux simulados | Só o sistema real | Grande |
| Fontes, vozes, dispositivos de mídia, retângulos, WebGPU, resolução de tela | Não tem | Médio, por script |
| Proteção contra varredura de portas locais | Não tem | Médio |
| Nome do dispositivo, endereço MAC e TLS | Não tem | Só com motor próprio |

### 4. Organização e integração

| Recurso no AdsPower | Na Colmeia hoje | Esforço |
| --- | --- | --- |
| Modelos de perfil (até 5 por conta) | Duplicar configuração | Pequeno |
| Contas por perfil, com 2FA | ✔ Aba Conta, usada pelos roteiros | Feito |
| Etiquetas e categorias de extensões (até 20 extensões cada) | Grupos; extensão para todos ou por perfil | Pequeno |
| Limpar cache, histórico ou cookies por tipo | Não tem | Pequeno |
| Favoritos padrão e bloqueio de endereços | Não tem | Pequeno |
| API para editar e apagar perfis, grupos, proxies e cookies; servidor MCP; modo sem janela | ✔ Tudo isso | Feito |

### 5. Exige servidor

Membros e permissões, compartilhar perfis, registro de ações da equipe, sincronização em nuvem e uso
do mesmo perfil em vários aparelhos. Isso muda a natureza do app: hoje nada sai do computador. Para
uso individual, o backup automático numa pasta do Google Drive ou OneDrive cobre a cópia na nuvem.

## Onde a Colmeia já está à frente

Segundo a documentação lida:

- **Backup completo.** O AdsPower documenta backup local dos 5 últimos estados do cache e o resto
  pela nuvem dele. Aqui um único arquivo cifrado leva tudo e abre em qualquer PC com a senha.
- **Lixeira sem prazo.** Lá são 30 dias e exige assinatura.
- **Extensões e sincronizador em mais motores.** Lá os dois funcionam só no SunBrowser; aqui, em
  Brave, Edge, Chromium, Firefox e Chrome (este com a ressalva descrita no README).
- **Sem limite de perfis.** O plano gratuito de lá tem 2.
- **API sem limite de chamadas.** Lá vai de 2 a 10 por segundo, conforme a quantidade de perfis.

## Ordem sugerida

Atualizada em [comparacao-outros-apps.md](comparacao-outros-apps.md), que junta estes itens com os de
outros 17 apps.

1. ✔ Reabrir abas, formatos de cookie, bloqueio por mudança de país e link de troca de IP.
2. ✔ Roteiros com repetição, condição, planilha e agendamento.
3. ✔ Texto por janela, atrasos e atalhos no sincronizador.
4. ✔ Criar perfis em lote por planilha.
5. ✔ API completa e servidor MCP.
6. ✔ Firefox por meio do Camoucat (antigo Camoufox).

## Ideias próprias

Não vêm da comparação; foram pedidas em 21/12/2026.

- ✔ **Manter abas ativas.** As abas do perfil continuam rodando escondidas atrás de outra ou com a
  janela minimizada, para deixar um app ou jogo em uso. Medido no Brave, no Edge e no Chrome, com uma
  página que desenha sem parar:

  | Situação | Quadros por segundo | Temporizadores por segundo |
  | --- | --- | --- |
  | Aba visível | 75 | 62 |
  | Escondida, comum | 0 | 1, e 0 depois de 5 minutos |
  | Escondida, só com foco emulado | 1 a 2 | 62 |
  | Escondida, mantida ativa (foco emulado e captura) | 75 | 62 |

  A última linha se manteve igual aos 6 minutos e meio, depois de recarregar e de trocar de site. Doze
  abas paradas mantidas ativas não aumentaram o gasto de processador de forma perceptível. Não foi
  medido por horas, com a tela bloqueada nem na bateria. No Firefox, a aba escondida também continua, mas a janela
  minimizada para de desenhar.
- ✔ **Miniaturas dos perfis abertos.** Em Janelas, a visualização Miniaturas mostra os perfis abertos
  por grupo, com a imagem da aba que está na frente e a lista das outras.

## Fontes

- <https://help.adspower.com/docs/synchronizer>, `/Bulk-Create`, `/creating_browser_profiles`,
  `/Profile-Templates`, `/trash`, `/Cache-Data`, `/Cookie-Robot`, `/proxy_list`, `/extensions`,
  `/Extension-Catalogue`, `/members`, `/action_logs`, `/global_settings`, `/rpa`
- <https://rpa-doc-en.adspower.com/>
- <https://localapi-doc-en.adspower.com/>, páginas `Awy6Dg`, `Lb8pOg`, `Open-Browser-V2` e `Rdw7Iu`
- <https://www.adspower.com/>
