# Design do Apex

O Apex segue a linguagem visual do Notion: página branca (ou quase preta), sidebar levemente tingida, cinzas quentes, texto denso e quase nenhuma linha. Cor aparece em três lugares: ação (azul), etiquetas e estado.

Os valores vieram dos tokens publicados em notion.com. Não usamos o logo, as ilustrações nem a fonte proprietária (NotionInter); a nossa é a Inter variável, empacotada no app.

A fonte da verdade é `apps/desktop/src/styles.css`. Este arquivo explica como usá-la.

## Temas

Escuro em `:root`, claro em `:root[data-theme="light"]`. Componente nenhum escreve cor fixa; exceções: o terminal (`TerminalPane.tsx`, o xterm não lê variáveis CSS), as cores que o usuário escolhe para projetos (`Icon.tsx`) e as de tipo de arquivo (`FileTypeIcon.tsx`).

## Cores

| Papel | Token | Claro | Escuro |
|---|---|---|---|
| Página | `--bg-base` | `#ffffff` | `#191919` |
| Sidebar, faixa de abas, código | `--bg-muted` | `#f9f8f7` | `#202020` |
| Popover e diálogo | `--bg-elevated` | `#ffffff` | `#202020` |
| Linha apontada ou selecionada | `--bg-hover` | translúcido 5% | translúcido 8% |
| Pressionado, seleção forte | `--bg-pressed` | translúcido 10% | translúcido 13% |
| Texto | `--content-primary` | `#2c2c2b` | `#e6e5e3` |
| Texto de apoio, itens da sidebar | `--content-secondary` | `#5f5e59` | `#ada9a3` |
| Rótulo de seção, metadado | `--content-tertiary` | `#6e6b66` | `#9d9a95` |
| Ação principal | `--accent` | `#0075de` | `#0075de` |
| Foco e switch ligado | `--focus` | `#2783de` | `#2783de` |

- O Notion usa `#a19e99` (claro) e `#5f5e59` (escuro) no texto terciário, abaixo de 4,5:1. Aqui ele é mais forte de propósito.
- Etiquetas: pares `--tag-<matiz>-bg` / `--tag-<matiz>-ink` em gray, brown, orange, yellow, green, blue, purple, pink e red. Use sempre o par.
- Um só botão azul por área. O resto é `frosted` (contorno) ou `ghost` (só texto). `danger` é contorno vermelho.

## Tipografia

Inter variável, pesos 450 (texto), 550 (ênfase, item ativo), 650 (título), 750 (título de página).

| Uso | Tamanho |
|---|---|
| Rótulo, metadado, tooltip | `--fs-xs` 12px |
| Interface | `--fs-md` 14px |
| Conversa e descrição | `--fs-lg` 16px, linha 1,5 |
| Título de diálogo | `--fs-title` 17px |
| Título de página | `--fs-display` 30px |

Rótulos de seção ficam em 12px/550, sem caixa alta. Fonte mono só para código, caminho e versão.

## Forma e profundidade

- Raios: etiqueta 4, botão e campo 6, linha de lista 8, card 10, popover 14, diálogo 16.
- Sombras `--shadow-sm` a `--shadow-xl` já incluem o contorno de 1px; não some uma `border`.
- Divisória só entre regiões (sidebar, painel, rodapé de menu). Dentro de uma lista, use espaço.

## Organização da janela

1. **Faixa de abas (40px)**: botões da janela sobre a sidebar; as threads abertas são as abas, com `+` logo depois.
2. **Sidebar (248px)**, igual em todas as telas: seções no topo (só a aberta mostra o nome), Nova thread e Novo projeto, árvore de projetos; no pé, limites das assinaturas, configurações e versões das CLIs. `Ctrl+B` recolhe.
3. **Página**: caminho em 40px e conteúdo em coluna de 720px. O quadro de tarefas usa a largura toda.
4. **Painel lateral**: Git, Arquivos, Terminal e PRs.

Configurações é um diálogo sobre a tela atual. O detalhe da task abre ao lado do quadro.

## Componentes

- **Linha de lista**: 28px, ícone 18px, ações à direita só ao apontar ou focar. Ações secundárias vão no menu `…` (`ActionMenu`).
- **Menu** (`Menu`, `ActionMenu`): linhas de 30px, marca de escolhido à direita, ação destrutiva em grupo próprio no fim.
- **Diálogo** (`Modal`): `bare` quando o conteúdo traz o próprio cabeçalho. Esc fecha só o de cima.
- **Propriedades** (`.task-props`): nome à esquerda, valor à direita; o campo só aparece ao apontar ou focar.
- **Quadro**: raia com fundo no matiz da etapa, título em etiqueta com ponto; card com o título primeiro e as propriedades depois.

## Movimento

Cor e fundo respondem em 20ms; o que muda de lugar leva 150ms; menus surgem em 50ms só com opacidade. `data-motion="reduced"` e a preferência do sistema desligam tudo.

## Como conferir

`cd apps/desktop && npx vite --port 1420` e abra `http://localhost:1420/.qa/index.html?view=home&theme=light`. Os parâmetros estão no topo de `.qa/main.tsx`. Texto precisa de 4,5:1 também sobre a linha apontada.
