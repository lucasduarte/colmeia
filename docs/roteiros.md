# Roteiros

Um roteiro é uma lista de passos que roda em um ou mais perfis. Ele abre o navegador se for preciso
e, se você pedir, fecha no fim só os que abriu. Num mesmo perfil, roteiros rodam um de cada vez.

## Começar

- **Gravar:** use o navegador e cada clique, digitação, tecla, rolagem e página vira um passo. No fim, o roteiro
  abre no editor para você conferir. Senhas não são gravadas: no lugar entra `{{senha}}`, da aba Conta. Dados de
  cartão também não: viram `{{cartao}}`, `{{validade}}`, `{{mes_validade}}`, `{{ano_validade}}` e `{{cvv}}`, que você
  preenche por uma planilha.
- **Roteiros prontos:** modelos de entrar na conta, conferir logins, visitar sites, coletar uma lista,
  preencher formulário, vigiar um valor e fotografar. Troque endereços e seletores pelos do seu site.
- **Novo roteiro:** monta do zero.

Ao executar, **Abrir sem janela** roda os perfis escondidos. Perfis com senha precisam estar abertos antes.

## Passos

| Grupo | Passos |
| --- | --- |
| Página | Abrir endereço, esperar elemento, pausar, rolar, capturar tela, abrir aba, ir para a aba, fechar a aba |
| Elementos | Clicar, digitar, apertar tecla, escolher na lista, passar o mouse, enviar arquivo |
| Dados | Extrair dado, salvar na planilha, definir variável, gerar código 2FA, executar JavaScript |
| Decisões e repetições | Se, repetir, repetir enquanto, para cada elemento, para cada item da lista, sair da repetição, pular para a próxima volta, executar outro roteiro, encerrar |

- Entre um passo e outro, **Pausa** coloca uma espera ali mesmo, com o tempo da última que você colocou. **Pausa entre
  todos os passos** preenche o roteiro inteiro de uma vez, inclusive dentro dos blocos e entre uma volta e outra
  das repetições. Cada pausa sorteia um tempo entre o mínimo e o máximo; iguais, o tempo é fixo.
- **Ir para a aba** e **Fechar a aba** aceitam o número da aba na janela ou parte do título ou do endereço. `#2` é a
  segunda aba do próprio roteiro: a em que ele começou é a `#1`, e as que já estavam abertas não contam. `#p1` é a
  primeira que um site abriu. É assim que as gravações escrevem, para o roteiro valer em qualquer janela.
- **Fechar a aba** em branco fecha a atual e volta para a anterior. Fechar outra não sai da atual.
- Se o navegador for fechado no meio, o roteiro para em uns 3 segundos naquele perfil e diz o motivo.
- Clicar, digitar, escolher e extrair esperam o elemento por até 15 segundos. Clicar e digitar também esperam ele
  aparecer e ficar ativado.
- Se um aviso cobre o botão, o clique espera 3 segundos por ele sumir. Depois vai assim mesmo, e o registro da
  execução diz o que estava por cima.
- Algumas páginas trocam o campo por outro quando ele recebe o cursor, e as primeiras letras se perdem. O passo de
  digitar confere o campo e, nesse caso, digita de novo uma vez.
- Campos de data e hora aceitam `25/12/2026` e `14:30`.
- "Se" e "Repetir enquanto", com existir ou não existir, só contam o que está visível na página.
- Depois de um clique ou de uma tecla que abre outra página ou aba, o roteiro espera ela carregar e
  continua nela.
- Avisos da página, como "Tem certeza?", são aceitos sozinhos enquanto o roteiro roda.
- **Se falhar, continuar no próximo passo** fica em "Mais opções" de cada passo. Sem isso, a falha
  encerra o roteiro naquele perfil, com uma imagem da tela na pasta de resultados.
- "Encerrar" marcado **como falha** sempre encerra, mesmo dentro de um passo que tolera erros.

## Seletores

| Exemplo | O que acha |
| --- | --- |
| `#email`, `button[type=submit]` | CSS |
| `texto=Entrar` ou `text=Entrar` | O elemento com esse texto; o texto exato tem preferência. Os dois valem em qualquer língua do app |
| `xpath=//a[2]` | XPath |
| `.produto >> 3 >> h2` | O `h2` dentro do terceiro `.produto` |
| `iframe[name=pagamento] >> #numero` | O campo dentro de um quadro, mesmo de outro site |

Quadros precisam aparecer no seletor. Componentes com DOM próprio não: `#email` acha o campo dentro deles. Depois
de `>>`, um XPath que começa com `/` passa a contar a partir do elemento anterior.

## Variáveis

Escreva `{{nome}}` em qualquer campo. Acentos e maiúsculas não importam. Um nome que não existe
encerra o passo com erro, em vez de digitar `{{emial}}` num site.

| Variável | Valor |
| --- | --- |
| `{{perfil}}`, `{{indice}}`, `{{notas}}` | Nome do perfil, posição dele na execução e anotações |
| `{{usuario}}`, `{{senha}}`, `{{chave2fa}}` | Da aba Conta do perfil; não aparecem nos resultados |
| `{{url}}`, `{{titulo}}` | Da aba atual |
| `{{data}}`, `{{hora}}` | Do computador |
| `{{aleatorio:1-100}}`, `{{sorteio:Oi\|Olá}}` | Um número ou um dos textos |
| `{{volta}}`, `{{elemento}}`, `{{item}}` | Dentro de uma repetição |
| `{{linha}}` | Número da linha da planilha |

Todas têm também um nome em inglês, que vale sempre: `{{profile}}`, `{{index}}`, `{{notes}}`, `{{username}}`,
`{{password}}`, `{{key2fa}}`, `{{title}}`, `{{date}}`, `{{time}}`, `{{random:1-100}}`, `{{pick:Oi\|Olá}}`, `{{iteration}}`,
`{{element}}` e `{{row}}`. Com o app em outra língua, são esses que a tela mostra. Se uma planilha tem uma coluna
com o mesmo nome, vale a coluna.

"Extrair dado", "Definir variável", "Gerar código 2FA" e "Executar JavaScript" criam outras. No
JavaScript, a senha e a chave de 2FA só chegam à página se o código escrever `vars.senha`, `vars.chave2fa`, `vars.password`
ou `vars.key2fa`. Use `vars.email` ou `vars["nome completo"]`, com o nome em minúsculas e sem acento. Se o passo falhar ou
não devolver nada, a variável fica vazia, em vez de guardar o valor da volta anterior.

"Definir variável" com um texto de várias linhas cria uma lista, uma linha por item, para usar em "Para
cada item da lista".

"É maior que" e "é menor que" entendem `R$ 1.234,56`, `1,234.56`, `0,350` e `87%`. Um texto com mais de um número, como
`3 de 10`, dá erro em vez de escolher um deles.

## Planilha de entrada

Escolhida ao executar ou agendar. Aceita `.xlsx`, `.xls`, `.ods`, `.csv` e `.txt`. A primeira linha tem
os nomes das colunas, e cada coluna vira uma variável. Em `.txt`, cada linha é o valor de `{{texto}}`.

- **Uma linha por perfil:** a primeira linha vai para o primeiro perfil, e assim por diante.
- **Todas as linhas, repartidas:** o roteiro roda uma vez por linha, com as linhas divididas entre os
  perfis. Se uma falhar, as outras continuam.
- Com uma coluna `perfil`, cada linha vai para o perfil com aquele nome, nos dois modos.

## Planilha de saída

"Salvar na planilha" junta as linhas de todos os perfis em um `.xlsx` na pasta da execução. Cada linha
do campo descreve uma coluna:

```
Produto = {{produto}}
Preço = {{preco}}
```

Números entram como número quando não há dúvida. `1.299`, `00123` e `10.50` ficam como texto, iguais ao que o site
mostrou. O arquivo aparece quando a execução termina. Até lá, as linhas ficam em `<nome>.parcial.jsonl`, que
sobrevive se o app for encerrado no meio.

Uma célula do Excel guarda até 32.767 caracteres. Textos maiores são cortados na planilha, a execução avisa, e todas as
linhas ficam inteiras ao lado, em `<nome>.completo.jsonl`.

## Exemplo: coletar todas as páginas de uma loja

```
1    Abrir endereço           loja.com/produtos
2    Repetir enquanto         existir .produto
2.1    Para cada elemento     .produto
2.1.1    Extrair dado         {{elemento}} >> h2       guardar como produto
2.1.2    Salvar na planilha   produtos                 Produto = {{produto}}
2.2    Se                     não existir texto=Próxima
2.2.1    Sair da repetição
2.3    Clicar                 texto=Próxima
```

## Agendamentos

Uma vez, em dias da semana, todo mês ou a cada N minutos, no horário do computador, também depois de uma viagem que
troque o fuso dele. O app precisa estar aberto, mas a janela pode ser fechada: **Ao fechar a janela, continuar na
bandeja**, em **API e ajustes**, já vem ligado.

- Com mais de 5 minutos de atraso, a vez é perdida e a tela avisa. **Recuperar se perder a hora** faz
  rodar assim que o app voltar.
- Se a execução anterior ainda não terminou, a nova é pulada.
- Quando algum perfil falha, o Windows mostra um aviso com o motivo. Junto com "Encerrar" marcado **como falha**, isso
  serve para vigiar um preço, como no modelo pronto.
- Ao adicionar perfis de um backup, os agendamentos voltam desligados. Ao substituir tudo, ou num app vazio, voltam como
  estavam: desligue-os num dos computadores se os dois forem ficar em uso.
