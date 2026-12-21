# Apex: especificação da v1

20 de dez. de 2026 · @Railson Almeida

## Resumo

O Apex é um aplicativo desktop de código aberto para Linux, Windows e macOS que reúne os agentes de código de um desenvolvedor em um só lugar, em conversas e em um quadro de tarefas.

- **Público:** quem já paga por mais de uma IA e hoje alterna entre terminais, editores e apps.
- **Diferencial:** um fluxo em etapas, com um modelo por etapa e aprovação do plano antes de escrever código.
- **Promessa:** o app pesa pouco na máquina e nunca vê a senha das contas. Nenhum PR é mesclado sem o usuário.

As telas estão no [protótipo navegável](https://claude.ai/code/artifact/7f7c8bc7-d932-4b95-b113-53476af6b193). Os dados dele são de exemplo.

| Área | Entra na v1 | Fica para depois |
| --- | --- | --- |
| Agentes | Claude Code e Codex | Gemini, OpenCode, DeepSeek, outros provedores |
| Contas | Várias por provedor, com limite de agentes em cada uma | Escolha automática de conta |
| Threads | Conversa, parar, retomar, agrupar por projeto ou status | Busca no histórico, compartilhar conversa |
| Quadro | Sete etapas, fila, aprovação do plano, modelo por etapa | Etapas personalizadas, tarefas que dependem de outras |
| Painel | Arquivos, mudanças do Git, PR no GitHub, terminal | Editor de código, GitLab, Bitbucket |
| Plataformas | Linux, Windows e macOS | Projetos dentro do WSL, celular, execução em servidor remoto |

A v1 começa com dois agentes. O protótipo mostra cinco, mas cada um tem login, protocolo e falhas próprios.

## Stack

A proposta é Tauri 2, com núcleo em Rust e interface em React, e o núcleo isolado da interface. Esse isolamento permite trocar a interface por uma nativa se a meta de memória no Windows não for atingida.

Usar Rust não garante, sozinho, um app leve. O Tauri desenha a tela com o navegador do sistema, que [no Windows é o WebView2, baseado em Chromium](https://v2.tauri.app/reference/webview-versions/).

| Memória de um app vazio | Tauri | Electron |
| --- | --- | --- |
| Linux | 95 MB | 595 MB |
| macOS | 97 MB | 368 MB |
| Windows | 313 MB | 282 MB |

Os valores são do [comparativo da PkgPulse](https://www.pkgpulse.com/guides/electron-vs-tauri-2026), feito em servidores de teste. [Outra medição no Windows 11](https://dawloom.com/blog/tauri-vs-electron-vs-wpf-benchmark/), que conta só a memória privada, chegou a 141,6 MB no Tauri e 143,3 MB no Electron. Os dois apps nativos mais leves ficaram entre 55 e 62 MB.

| Opção | A favor | Contra |
| --- | --- | --- |
| **Tauri 2 + React** (proposta) | Aproveita o design pronto e o domínio de React; leve no Linux e no macOS | Sem ganho de memória no Windows; três motores de tela para testar |
| GPUI, nativo em Rust | Sem navegador embutido; é a base do editor Zed | Interface inteira refeita em Rust; [repositório próprio só desde 9/12/2026](https://zed.dev/blog/gpui-own-repository) |
| Electron | Mesma tela nos três sistemas | Maior em disco e mais pesado no Linux e no macOS |

### Bibliotecas do núcleo

| Função | Escolha | Motivo |
| --- | --- | --- |
| Processos e fila | `tokio` | Muitos agentes em paralelo sem uma thread do sistema para cada um |
| Terminal | [`portable-pty`](https://crates.io/crates/portable-pty) 0.9 | Mesma interface nos três sistemas. Última versão é de fevereiro de 2025 |
| Banco local | [`rusqlite`](https://crates.io/crates/rusqlite) 0.44 | SQLite embutido, sem serviço separado |
| Chaves de API | [`keyring`](https://crates.io/crates/keyring) 4.2 | Usa o cofre de senhas de cada sistema |
| Arquivos alterados | [`notify`](https://crates.io/crates/notify) 9 | Recebe avisos do sistema em vez de reler pastas |
| Git e PR | Programas `git` e `gh` instalados | Respeita credenciais, assinatura e hooks do usuário |

## Arquitetura

O núcleo decide, grava e controla os agentes; a interface só mostra e envia comandos. O núcleo é uma biblioteca Rust que não importa nada do Tauri.

*Diagram: O núcleo em Rust funciona sem depender da interface (arquitetura da v1)*

- **Interface fechada ou travada:** os agentes continuam e o estado não se perde.
- **Queda do app:** ao reabrir, cada tarefa que estava rodando aparece como interrompida, com opção de retomar.
- **Linha de comando:** o mesmo núcleo ganha um executável de teste, usado na etapa 1 antes de existir interface.
- **Fechar a janela:** por padrão, o app vai para a bandeja enquanto houver agente rodando. Sem agentes, ele encerra.

## Metas de consumo

O app sozinho, sem agentes, deve ficar em até 150 MB no Linux e no macOS e em até 250 MB no Windows. Estes números são uma proposta inicial, a confirmar na etapa 0.

| Medida | Meta | Condição |
| --- | --- | --- |
| Memória no Linux e no macOS | até 150 MB | Janela aberta, 10 threads, nenhum agente |
| Memória no Windows | até 250 MB | Mesma condição, somando os processos do WebView2 |
| Memória na bandeja | até 60 MB | Janela fechada, agentes rodando |
| Processador parado | até 1% de um núcleo | Nenhum agente |
| Processador com 5 agentes | até 10% de um núcleo | Texto chegando nas 5 conversas |
| Abertura | até 1,5 s | Do clique até a lista de threads |
| Instalador | até 20 MB | Sem contar o WebView2 |

A memória contada é a privada, somando todos os processos do app. A dos agentes aparece separada, porque cada um é um programa próprio e o Apex não controla quanto ele usa.

### Regras para cumprir as metas

1. Na bandeja, o app destrói a janela e o navegador embutido. Só o núcleo continua.
2. O texto dos agentes chega à interface em blocos a cada 100 ms, não palavra por palavra.
3. Conversas e mudanças longas desenham só o que está visível.
4. Só o projeto aberto é observado, e a aba Arquivos lê uma pasta por vez.
5. O terminal nasce quando a aba é aberta e morre depois de 10 minutos sem uso nem processo rodando.
6. O agente parado à espera do usuário é encerrado depois de 5 minutos. A conversa é retomada pelo identificador da sessão.
7. Um teste automático mede memória e processador nos três sistemas. Uma piora acima de 10% reprova a mudança.

O disco também conta: cada tarefa usa uma cópia de trabalho do projeto, e as dependências podem pesar mais que o código. A cópia sai depois do merge, e a tela Dados mostra quanto elas ocupam.

## Agentes, contas e modelos

O Apex executa o programa oficial de cada provedor, instalado pelo usuário, e não fala direto com as APIs dos modelos. Assim a assinatura continua sendo usada pelo programa que o provedor autoriza.

| Agente | Como conecta | Login | Versão |
| --- | --- | --- | --- |
| Claude Code | [`claude -p`](https://code.claude.com/docs/en/headless) com entrada e saída em `stream-json` | Feito no próprio Claude Code | v1 |
| Codex | [`codex app-server`](https://learn.chatgpt.com/docs/app-server), por JSON-RPC na entrada e saída padrão | Iniciado pelo app, concluído no navegador | v1 |
| Gemini CLI | [`gemini --acp`](https://agentclientprotocol.com/get-started/agents) | Só chave de API paga | depois |
| OpenCode | [`opencode acp`](https://agentclientprotocol.com/get-started/agents) | Feito no próprio OpenCode | depois |
| DeepSeek | Pelo OpenCode, a validar | Chave de API | depois |

O [Agent Client Protocol](https://agentclientprotocol.com/get-started/agents) (ACP) é um padrão comum entre editores e agentes. Um único adaptador ACP deve cobrir Gemini, OpenCode e os próximos.

O Gemini fica para depois também por mudança do Google. Desde 18/6/2026, o Gemini CLI [não atende mais assinaturas AI Pro e Ultra](https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/), que passaram para o Antigravity CLI.

### O que todo adaptador precisa oferecer

- Iniciar, retomar, interromper e encerrar uma sessão.
- Entregar eventos iguais para a interface: texto, uso de ferramenta, arquivo alterado, pedido de permissão, erro e fim.
- Repassar o pedido de permissão ao usuário e devolver a resposta.
- Dizer quais modelos e níveis de raciocínio a conta tem.
- Avisar quando o limite da conta foi atingido e quando ele volta, se o provedor informar.

### Contas

- Cada conta tem uma pasta de configuração própria. No Claude Code, ela é definida por `CLAUDE_CONFIG_DIR`; no Codex, por `CODEX_HOME`, a validar.
- O núcleo remove `ANTHROPIC_API_KEY` e variáveis parecidas do ambiente do agente. Sem isso, a chave pode valer mais que a assinatura escolhida.
- Cada conta tem um número de vagas. Um agente ocupa uma vaga do início ao fim da etapa.
- Cada projeto lista as contas permitidas. A reserva nunca usa uma conta fora da lista.

### Modelos

No Codex, a lista e os níveis de raciocínio vêm de `model/list`. No Claude Code, o app usa os apelidos (`opus`, `sonnet`, `haiku`, `fable`), que [apontam para a versão atual](https://code.claude.com/docs/en/model-config). Se o modelo salvo deixar de existir, a tarefa para e pede outro.

## Motor do quadro

Uma tarefa avança sozinha, mas para em dois pontos: a aprovação do plano e o merge do PR.

*Diagram: A tarefa só avança sozinha entre as suas duas decisões (fluxo de uma tarefa · 7 etapas, 2 decisões)*

| Etapa | O agente pode | Sai da etapa com |
| --- | --- | --- |
| Searching | Ler o projeto e a web | Resumo do que encontrou, com arquivos e links |
| Planning | Só ler | Passos, arquivos que vão mudar e testes previstos |
| Implementation | Editar e rodar comandos na cópia de trabalho | Commits e resultado dos testes |
| Review | Ler e rodar testes | Aprovação ou lista de problemas, mais o que ela não conseguiu verificar e só o usuário pode (verificações manuais) |
| Done | Nada; o núcleo faz push e abre o PR | Link do PR e verificações |

### Regras

1. **Passagem entre etapas:** cada etapa começa uma sessão nova e recebe só o texto de saída das anteriores. É isso que permite trocar de provedor no meio.
2. **Fila:** a ordem é a do To do. A tarefa entra quando há vaga na conta escolhida para Searching.
3. **Limite atingido:** a tarefa usa a reserva da etapa, se a conta for permitida no projeto. Senão, espera.
4. **Voltas:** depois de 3 idas e voltas entre Review e Implementation, a tarefa para e espera o usuário, que pode pedir mais uma volta ou **aprovar mesmo assim**: o núcleo faz push e abre o PR como se o Review tivesse aprovado, com os pontos em aberto do último Review listados no PR.
4a. **Veredito do Review:** só rejeita por problema real na mudança (bug, código que falta ou está errado, teste que dava para escrever e rodar no ambiente dele, teste que roda e falha, plano não seguido). O que depende de credenciais ou contas do usuário, de serviços externos reais, de um ambiente completo no ar, de navegador ou de rede bloqueada não é motivo para rejeitar: vai para a lista de verificações manuais, que aparece na tarefa e no PR (seção "To verify manually", com `- [ ]`), e o Review aprova se o código estiver certo. O Implementation nunca recebe essa lista.
5. **Cópia de trabalho:** cada tarefa tem um worktree e uma branch `apex/<nome>`, criados ao sair do To do, a partir da branch padrão do `origin` (atualizada antes) ou da local, conforme as Configurações.
6. **Merge:** quando o PR é mesclado, no app ou no GitHub, a tarefa sai do quadro e o worktree é removido. Mudança fora de commit impede a remoção e gera aviso.
7. **Mover à mão:** pular etapas é permitido. Voltar descarta a saída das etapas seguintes, com confirmação.

Conversa e tarefa são a mesma coisa vista de dois jeitos. Toda tarefa tem uma thread; uma thread avulsa só entra no quadro se o usuário quiser.

## Dados e segurança

Tudo fica no computador do usuário. O Apex não tem servidor próprio na v1.

| Dado | Onde fica | Observação |
| --- | --- | --- |
| Projetos, threads, tarefas, eventos | SQLite | Cada evento é gravado antes de aparecer na tela |
| Saída bruta dos agentes | Arquivos compactados | Apagados depois de 30 dias |
| Chaves de API | Cofre do sistema | Nunca no banco, no registro ou na exportação |
| Login das assinaturas | Pasta de cada programa oficial | O Apex não lê nem copia |
| Cópias de trabalho | `~/.apex/worktrees` | Fora da pasta do projeto, para não aparecer no Git |

### Regras de segurança

- **Confiar no projeto:** abrir um projeto novo pede confirmação. O `claude -p` [executa hooks e servidores MCP do repositório sem perguntar](https://code.claude.com/docs/en/headless), então um projeto baixado da internet poderia rodar código.
- **Permissão do agente:** o padrão é “Acesso total”: o núcleo responde “permitir” aos pedidos do provedor, e o app só para para aprovar o plano e no fim, com o PR. O que faz `git push` ou usa o `gh` continua indo para a pessoa. O padrão pode ser trocado nas configurações, cada thread e tarefa pode mudar o seu, e o cartão de permissão tem o botão “Modo automático”. “Edita sem perguntar” vale por thread e nunca vira padrão sozinho.
- **Branch principal:** nenhum agente faz push nela. O núcleo só envia branches `apex/`.
- **Conteúdo de terceiros:** texto de issue, página ou PR pode tentar dar ordens ao agente. Searching e Planning não editam nada, o que limita o estrago antes da aprovação.
- **Interface:** o navegador embutido não abre páginas externas e só chama os comandos liberados.
- **Telemetria:** desligada. O relatório de erro é enviado só quando o usuário manda.

## Diferenças entre sistemas

O núcleo é o mesmo nos três. O que muda é terminal, processos, cofre de senhas e distribuição.

| Ponto | Linux | Windows | macOS |
| --- | --- | --- | --- |
| Versão mínima proposta | Ubuntu 22.04 e Debian 12 | Windows 11 | macOS 14 |
| Motor da tela | WebKitGTK, varia por distribuição | WebView2 | WKWebView, atualiza com o sistema |
| Pacote | `.deb` e AppImage | Instalador `.exe` | `.dmg` |
| Assinatura | Chave própria | Certificado pago | Conta de desenvolvedor da Apple e notarização |
| Cofre | Secret Service | Gerenciador de Credenciais | Keychain |
| Terminal | Pty do sistema | ConPTY, com PowerShell por padrão | Pty do sistema |
| Parar agente | Encerra o grupo de processos | Encerra o Job Object | Encerra o grupo de processos |
| Botões da janela | À direita | À direita | À esquerda |

Três pontos pedem teste cedo:

- **PATH no macOS e no Linux:** app aberto pelo menu não recebe o PATH do terminal. O núcleo precisa achar `claude`, `codex`, `git` e `gh` por conta própria e deixar o usuário corrigir o caminho.
- **Windows com WSL:** muitos projetos e agentes ficam dentro do WSL. A v1 cobre só projetos no Windows e avisa quando a pasta é do WSL. O suporte vem em uma versão futura.
- **Linux sem cofre de senhas:** ambientes enxutos não têm Secret Service. Nesse caso, a chave de API é pedida a cada abertura.

## Ordem de entrega

A ordem ataca primeiro os dois maiores riscos: o consumo no Windows e a conversa com os agentes. A etapa 0 decide a interface.

1. **Etapa 0, medição:** a tela de threads com dados falsos, em Tauri e em GPUI, medida nos três sistemas. Se o Tauri passar de 250 MB no Windows e o GPUI ficar abaixo da metade, a interface muda para GPUI.
2. **Etapa 1, núcleo em linha de comando:** adaptadores de Claude Code e Codex, contas separadas, gravação e retomada. Sem interface.
3. **Etapa 2, threads:** conversa, permissões, seletor de modelo e aba Git.
4. **Etapa 3, quadro:** etapas, fila, aprovação, voltas e PR.
5. **Etapa 4, acabamento:** terminal, arquivos, configurações, avisos, instaladores assinados e atualização.
6. **Beta:** grupo pequeno de desenvolvedores, com pelo menos dois em cada sistema.

### Critérios de aceite

- [ ] As metas de consumo passam nos três sistemas
- [ ] Duas contas do Claude rodam ao mesmo tempo sem misturar login nem histórico
- [ ] Uma tarefa vai de To do até PR aberto usando dois provedores diferentes
- [ ] Encerrar o app à força com 5 agentes rodando não perde mensagem já exibida
- [ ] Parar um agente encerra também os processos que ele abriu
- [ ] Nenhuma etapa antes da aprovação altera arquivo do projeto
- [ ] Nenhuma chave de API aparece no banco, no registro ou na exportação
- [ ] A tarefa sai do quadro quando o PR é mesclado direto no GitHub
- [ ] Alguém de fora do projeto compila e roda o app em cada sistema seguindo só o README

## Código aberto

O repositório é público desde a etapa 0, e a comunidade entra primeiro pelos adaptadores de agente. Cada adaptador é uma peça pequena, com contrato e testes próprios, então dá para contribuir sem conhecer o resto do app.

| Momento | O que fica público | Que ajuda pedir |
| --- | --- | --- |
| Etapa 0 | Medição de Tauri e GPUI, com código e resultados | Rodar a medição em outras máquinas |
| Etapa 1 | Núcleo em linha de comando e contrato do adaptador | Relatos de erro com Claude Code e Codex |
| Etapa 3 | App utilizável, sem instalador assinado | Adaptadores de Gemini e OpenCode, para depois da v1 |
| Beta | Instaladores e roteiro público | Testes por sistema, traduções e documentação |

- **Licença:** a proposta é Apache 2.0. É permissiva e inclui cessão de patentes. O GPUI usa a mesma.
- **Idioma:** código, issues e documentação em inglês, com README também em português. A interface nasce nos dois idiomas, com os textos fora do código desde a etapa 2.
- **Adaptadores:** entram por PR e são compilados com o app. A v1 não baixa extensões, porque um adaptador executa programas no computador do usuário.
- **Marcas:** o nome e o ícone do app não usam marcas dos provedores. A Anthropic [permite dizer em texto que o app executa o Claude Code](https://code.claude.com/docs/en/legal-and-compliance), mas não usar o nome no produto.
- **Custo fixo:** o certificado do Windows e a conta de desenvolvedor da Apple são pagos. Até haver patrocínio, saem do bolso do mantenedor.
- **Arquivos obrigatórios no início:** licença, guia de contribuição, código de conduta e canal privado para falhas de segurança.

## Riscos

| Risco | Efeito | Resposta |
| --- | --- | --- |
| Provedor restringe o uso da assinatura por outro app | Perde o agente mais usado | Executar só o programa oficial sem modificação, aceitar chave de API e confirmar as regras antes da beta |
| Programa oficial muda comando ou formato | Agente para de funcionar | Testar cada versão nova e avisar qual versão é aceita |
| Consumo alto no Windows | O principal argumento do app cai | Etapa 0 e núcleo separado da interface |
| Concorrência gratuita, como o [T3 Code](https://github.com/pingdotgg/t3code) | Pouco motivo para trocar ou contribuir | Focar no fluxo por etapas com aprovação do plano |
| Aprender Rust durante o projeto | Etapas 0 e 1 mais lentas | Começar pela linha de comando, com o núcleo do Faxina como base comum |
| Manutenção concentrada em uma pessoa | Issues e PRs parados afastam a comunidade | Escopo fechado na v1, adaptadores abertos a contribuição e um segundo mantenedor até a beta |

Sobre o primeiro risco: a Anthropic [não permite que outros apps ofereçam login do Claude](https://code.claude.com/docs/en/legal-and-compliance), mas aceita que o usuário entre na conta dele pelo Claude Code original. A mesma página pede chave de API a quem cria produtos com o Agent SDK, e a documentação trata o `claude -p` como parte dele. A página não menciona exceção para código aberto, então é preciso confirmar com a Anthropic antes da beta.

## Decisões em aberto

- [ ] As metas de memória estão no nível certo?
- [ ] Exigir o `gh` instalado para PR, ou fazer login no GitHub dentro do app?
- [ ] Nome definitivo
- [ ] Licença Apache 2.0 ou MIT?
- [ ] Quem pode ser o segundo mantenedor?
