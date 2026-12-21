// The prototype's data (.specs/telas), in the shapes of crates/core/src/model.rs. Text is
// Portuguese on purpose: it stands for what the agents and the repositories contain.
import type {
  Branches,
  Account,
  AccountUsage,
  Activity,
  BoardConfig,
  ChangedFile,
  DiffLine,
  Item,
  ItemBody,
  ModelInfo,
  Note,
  Plan,
  Project,
  PullRequest,
  ReviewReport,
  Selection,
  Settings,
  Stage,
  Status,
  Thread,
  ToolCall,
} from "../types";

const MIN = 60_000;
export const sel = (accountId: string, model: string, effort: string | null): Selection => ({ accountId, model, effort });

// ---- accounts. Only two providers exist in v1, so the prototype's Gemini and DeepSeek accounts
// are a Claude and a Codex account that carry those models, to keep every row of the picker.
const N5 = ["low", "medium", "high", "xhigh", "max"];
const m = (id: string, name: string, description: string, efforts: string[], defaultEffort: string): ModelInfo => ({
  id, name, description, efforts, defaultEffort,
});
const CLAUDE = [
  m("opus", "Opus 5.5", "Programação e tarefas de várias etapas", N5, "medium"),
  m("fable", "Fable 5.2", "As tarefas mais difíceis e longas", N5, "medium"),
  m("sonnet", "Sonnet 5.5", "Tarefas leves e bem definidas", N5, "medium"),
  m("haiku", "Haiku 5.5", "O mais rápido, para tarefas simples", N5, "medium"),
];
const CHATGPT = [
  m("sol", "GPT-6.2 Sol", "Código e trabalho do dia a dia", N5, "medium"),
  m("astra", "GPT-6.3 Astra", "Trabalho difícil, de ponta a ponta", N5, "low"),
  m("terra", "GPT-6.1 Terra", "Rápido, bom com texto e telas", N5, "medium"),
  m("luna", "GPT-6 Luna", "Tarefas repetidas e bem definidas", N5, "high"),
];
const GEMINI = [
  m("neon", "Gemini Neon", "Código complexo, com resposta rápida", ["low", "medium", "high", "xhigh"], "high"),
  m("carbon", "Gemini Carbon", "Raciocínio mais forte, para código difícil", ["low", "medium", "high"], "medium"),
  m("helium", "Gemini Helium", "Muitas tarefas em paralelo", ["minimal", "low", "medium", "high", "xhigh"], "high"),
];
const DEEPSEEK = [
  m("pro", "DeepSeek V4 Pro", "O modelo maior, para código", ["low", "high", "max"], "high"),
  m("flash", "DeepSeek V4.1 Flash", "Mais rápido e barato", ["low", "high", "max"], "high"),
];
export const MODELS_BY_PROVIDER = { claude: CLAUDE, codex: CHATGPT } as const;

type Identity = Pick<Account, "email" | "plan" | "color">;
const NO_IDENTITY: Identity = { email: null, plan: null, color: null };
const acct = (id: string, provider: Account["provider"], kind: Account["kind"], name: string, slots: number, inUse: number, models: ModelInfo[], who: Identity = NO_IDENTITY): Account =>
  ({ id, provider, kind, name, slots, inUse, state: { type: "ready" }, models, ...who });

export const accounts = (): Account[] => [
  acct("cp", "claude", "subscription", "Pessoal", 1, 0, CLAUDE, { email: "ana@example.com", plan: "pro", color: "teal" }),
  acct("ct", "claude", "subscription", "Trabalho", 2, 1, CLAUDE, { email: "ana.souza@example.org", plan: "max", color: "purple" }),
  acct("gp", "codex", "subscription", "Pessoal", 1, 1, CHATGPT, { email: "ana@example.com", plan: "plus", color: "orange" }),
  acct("gm", "claude", "api_key", "Chave de API", 1, 1, GEMINI),
  acct("ds", "codex", "api_key", "Chave de API", 1, 0, DEEPSEEK),
];

export const projects = (): Project[] =>
  ["loja-web", "api-pagamentos", "app-mobile"].map((name) => ({ id: name, name, path: `/home/dev/${name}`, trusted: true, allowedAccounts: null }));

/** What the new-thread bar shows. The projects differ so every state of the bar can be seen: a full repository, one with no remote. */
export const branches = (projectId: string): Branches => {
  const local = (names: string[], used: Record<string, string> = {}) => names.map((name) => ({ name, inUse: used[name] ?? null }));
  if (projectId === "api-pagamentos") {
    return { isRepo: true, hasCommits: true, current: "main", detached: false, default: "main", hasRemote: false, local: local(["main", "webhook-retry", "refactor/pagamentos"]), remote: [], truncated: false };
  }
  return {
    isRepo: true, hasCommits: true, current: "feature/checkout-pix", detached: false, default: "main", hasRemote: true,
    local: local(["feature/checkout-pix", "main", "fix/cupom-duplicado", "apex/filtro-categoria"], { "apex/filtro-categoria": `/home/dev/.apex/worktrees/${projectId}/filtro-categoria` }),
    remote: ["main", "develop", "release/2.4", "feature/checkout-pix"],
    truncated: false,
  };
};

export const board = (): BoardConfig => ({
  stages: {
    searching: { selection: sel("gp", "sol", "medium"), reserve: sel("ds", "pro", "high") },
    planning: { selection: sel("cp", "opus", "high"), reserve: sel("ct", "opus", "high") },
    implementation: { selection: sel("gm", "neon", "high"), reserve: sel("ct", "sonnet", "medium") },
    review: { selection: sel("ct", "opus", "medium"), reserve: null },
  },
  approvePlan: true,
  maxRounds: 3,
  draftPr: false,
});

export const settings = (): Settings => ({
  theme: "light", language: "pt-BR", textSize: "normal", codeFont: "geist_mono", notify: true,
  keepDone: "forever", groupBy: "project", cardFields: [], programPaths: {}, defaultPermission: "full", newThreadWorkspace: "current", worktreeBase: "remote_default",
});

/** What the programs say about the subscriptions in the demo: one account near its limit, one past 90%. */
export const usage = (now: number): Record<string, AccountUsage["windows"]> => ({
  cp: [
    { kind: { type: "five_hours" }, usedPercent: 12, resetsAt: now + 2.5 * 3_600_000 },
    { kind: { type: "week" }, usedPercent: 34, resetsAt: now + 3 * 86_400_000 },
  ],
  ct: [
    { kind: { type: "five_hours" }, usedPercent: 78, resetsAt: now + 50 * MIN },
    { kind: { type: "week" }, usedPercent: 93, resetsAt: now + 4 * 86_400_000 },
    { kind: { type: "week_of_model", name: "Fable" }, usedPercent: 41, resetsAt: now + 4 * 86_400_000 },
  ],
  gp: [
    { kind: { type: "five_hours" }, usedPercent: 4, resetsAt: now + 4 * 3_600_000 },
    { kind: { type: "week" }, usedPercent: 2, resetsAt: null },
  ],
});

export const programs = () => [
  { name: "claude", path: "/usr/local/bin/claude", version: "2.1.0 (Claude Code)" },
  { name: "codex", path: "/usr/local/bin/codex", version: "codex-cli 0.9.0" },
  { name: "git", path: "/usr/bin/git", version: "2.47.0" },
  { name: "gh", path: "/usr/bin/gh", version: "2.60.0" },
];

// ---- threads and board tasks
type Spec = {
  id: string; project: string; title: string; description: string; status: Status; note: Note; sel: Selection;
  stage: Stage; branch?: string; rounds?: number; plan?: Plan; research?: string; review?: ReviewReport; pr?: PullRequest; age: number;
};
const work = (kind: Activity["kind"] | null, target = ""): Note => ({ type: "working", activity: kind ? { kind, target } : null });
const PLAN_FILTRO: Plan = {
  steps: [
    "Incluir preço mínimo e máximo na consulta do índice.",
    "Criar o controle de faixa na lateral da busca.",
    "Guardar a faixa na URL, para o link poder ser compartilhado.",
    "Testar faixa vazia, invertida e sem resultado.",
  ],
  files: ["lib/busca/consulta.ts", "components/busca/FaixaDePreco.tsx", "app/busca/page.tsx"],
  tests: [],
};
const file = (path: string, change: ChangedFile["change"], added: number, removed: number): ChangedFile => ({ path, change, added, removed });

export function pullRequests(now: number): Record<string, PullRequest> {
  return {
    next: {
      number: 181, url: "https://github.com/demo/loja-web/pull/181", title: "Atualiza Next.js", base: "main", state: "merged",
      checks: [{ name: "Build", state: "passed", seconds: 120 }, { name: "Testes", state: "passed", seconds: 41 }],
      files: [file("package.json", "modified", 3, 3), file("components/Imagem.tsx", "modified", 9, 14)],
      reviewedBy: "codex", reviewSummary: "Nenhum problema encontrado.", openedAt: now - 3 * 86_400_000,
    },
    login: {
      number: 184, url: "https://github.com/demo/app-mobile/pull/184", title: "Carrega a lista de países só quando precisa", base: "main", state: "open",
      checks: [{ name: "Build Android", state: "passed", seconds: 240 }, { name: "Build iOS", state: "passed", seconds: 300 }, { name: "Testes", state: "passed", seconds: 38 }],
      files: [file("src/telas/Login.tsx", "modified", 6, 64), file("src/telas/CampoTelefone.tsx", "modified", 22, 3), file("src/telas/Login.test.tsx", "added", 13, 0)],
      reviewedBy: "claude", reviewSummary: "Sem pendências. Sugere medir o tempo de abertura em um aparelho antigo antes de publicar.", openedAt: now - 6 * MIN,
    },
  };
}

/** What Review said about the bank integration, which it could not run against a real account. */
const REVIEW_BANCOS: ReviewReport = {
  verdict: "rejected",
  summary: "O código de sincronização está certo, mas o teste do caso de token expirado não cobre a renovação e a tela de erro ainda mostra o texto técnico.",
  problems: ["Falta um teste para a renovação do token expirado.", "A tela de erro mostra a mensagem do provedor sem traduzir."],
  manualChecks: [
    "Rodar o teste de conexão com a conta real do Pluggy (precisa das suas credenciais).",
    "Subir o ambiente completo e abrir a tela de bancos no navegador.",
    "Rodar os testes que precisam do banco de dados do projeto.",
  ],
};
const REVIEW_LOGIN: ReviewReport = {
  verdict: "approved",
  summary: "Sem pendências. Sugere medir o tempo de abertura em um aparelho antigo antes de publicar.",
  problems: [],
  manualChecks: ["Medir o tempo de abertura da tela em um aparelho Android antigo."],
};

const SPECS: Spec[] = [
  { id: "csv", project: "loja-web", title: "Exportar pedidos em CSV", description: "A loja precisa baixar os pedidos do mês em uma planilha.", status: "queued", note: { type: "none" }, sel: sel("cp", "opus", "medium"), stage: "backlog", age: 9 * 86_400_000 },
  { id: "offline", project: "app-mobile", title: "Abrir pedidos sem internet", description: "Guardar os últimos pedidos no aparelho para consulta sem conexão.", status: "queued", note: { type: "none" }, sel: sel("cp", "opus", "medium"), stage: "backlog", age: 8 * 86_400_000 },
  { id: "pix", project: "loja-web", title: "Checkout com Pix", description: "Adicionar Pix no checkout, com QR code que expira em 15 minutos e confirmação pelo webhook.", status: "running", note: work("edit", "a tela do QR code"), sel: sel("gm", "neon", "high"), stage: "implementation", branch: "apex/checkout-pix", age: 50 * MIN },
  { id: "filtro", project: "loja-web", title: "Filtro de preço na busca", description: "Filtrar a busca por faixa de preço, sem deixar a página mais lenta.", status: "needs_you", note: { type: "plan_ready" }, sel: sel("cp", "opus", "high"), stage: "planning", branch: "apex/filtro-preco", plan: PLAN_FILTRO, research: "O índice de produtos já guarda o preço. Não precisa de consulta nova ao banco, só de mais um filtro na que já existe.", age: 40 * MIN },
  { id: "cupom", project: "loja-web", title: "Cupom por categoria", description: "O cupom precisa valer só para algumas categorias.", status: "running", note: work("read", "as regras de desconto"), sel: sel("gp", "sol", "medium"), stage: "searching", branch: "apex/cupom-categoria", age: 20 * MIN },
  { id: "next", project: "loja-web", title: "Atualizar Next.js", description: "Atualizar o Next.js para a versão estável mais recente.", status: "done", note: { type: "pr_merged", number: 181 }, sel: sel("cp", "sonnet", "medium"), stage: "done", age: 3 * 86_400_000 },
  { id: "limite", project: "api-pagamentos", title: "Limite de tentativas no cartão", description: "Bloquear o cartão depois de 5 tentativas recusadas em 10 minutos.", status: "running", note: work(null), sel: sel("ct", "opus", "high"), stage: "planning", branch: "apex/limite-cartao", age: 15 * MIN },
  { id: "webhook", project: "api-pagamentos", title: "Webhook de estorno duplicado", description: "Alguns estornos entram duas vezes. A primeira revisão achou um caso sem teste e devolveu para Implementation.", status: "running", note: work(null), sel: sel("ct", "opus", "medium"), stage: "review", branch: "apex/estorno-duplicado", rounds: 1, age: 3 * 3_600_000 },
  { id: "bancos", project: "api-pagamentos", title: "Integração com bancos (Pluggy)", description: "Conectar as contas dos clientes pelo Pluggy e sincronizar os extratos.", status: "needs_you", note: { type: "too_many_rounds", rounds: 3 }, sel: sel("ct", "opus", "medium"), stage: "review", branch: "apex/integracao-bancos", rounds: 3, review: REVIEW_BANCOS, age: 70 * MIN },
  { id: "repasse", project: "api-pagamentos", title: "Renomear tabela de repasses", description: "Renomear a tabela repasse para transferencia. Parou porque a view relatorio_mensal depende dela.", status: "failed", note: { type: "failed", message: "A migração não rodou" }, sel: sel("gm", "neon", "high"), stage: "implementation", branch: "apex/renomear-repasses", age: 2 * 3_600_000 },
  { id: "boleto", project: "api-pagamentos", title: "Testes do módulo de boletos", description: "Escrever os testes que faltam no módulo de boletos.", status: "queued", note: { type: "waiting_account", account_id: "gp", resets_at: null }, sel: sel("gp", "sol", "medium"), stage: "todo", age: 30 * MIN },
  { id: "login", project: "app-mobile", title: "Tela de login lenta", description: "O app carregava a lista inteira de países antes de desenhar a tela. Agora ela só carrega quando a pessoa toca no campo de telefone.", status: "needs_you", note: { type: "pr_open", number: 184 }, sel: sel("cp", "opus", "medium"), stage: "done", branch: "apex/login-lento", review: REVIEW_LOGIN, age: 25 * MIN },
  { id: "notif", project: "app-mobile", title: "Notificação de entrega", description: "Avisar o cliente quando o pedido sair para entrega.", status: "queued", note: { type: "in_queue", position: 2 }, sel: sel("gp", "sol", "medium"), stage: "todo", age: 10 * MIN },
];

export function threads(now: number): Thread[] {
  const prs = pullRequests(now);
  return SPECS.map((s, i) => ({
    id: s.id, projectId: s.project, title: s.title, description: s.description, status: s.status, note: s.note,
    selection: s.sel, permission: "auto_edit", stage: s.stage, position: i + 1,
    branch: s.branch ?? (s.stage === "backlog" ? null : "main"),
    worktree: s.branch ? `/home/dev/.apex/worktrees/${s.project}/${s.branch.split("/")[1]}` : null,
    base: s.branch ? { type: "remote", name: "main" } : null,
    stageModels: {}, reviewRounds: s.rounds ?? 0, plan: s.plan ?? null, research: s.research ?? null, review: s.review ?? null,
    pr: prs[s.id] ?? null, createdAt: now - s.age - 5 * MIN, updatedAt: now - s.age,
  }));
}

// ---- conversations
const call = (id: string, kind: Activity["kind"], target: string, status: ToolCall["status"] = "done", added: number | null = null, removed: number | null = null): ToolCall =>
  ({ id, activity: { kind, target }, status, added, removed });
const user = (text: string): ItemBody => ({ type: "user", text });
const agent = (text: string): ItemBody => ({ type: "agent", text });
const tools = (calls: ToolCall[]): ItemBody => ({ type: "tools", calls });

const READS = ["app/api/checkout/route.ts", "app/checkout/page.tsx", "components/checkout/Resumo.tsx", "lib/pagamentos/webhook.ts", "lib/pedidos/pedido.ts", "lib/pedidos/tipos.ts", "lib/pagamentos/cartao.ts", "package.json", "README.md"];

export function conversations(): Record<string, ItemBody[]> {
  return {
    pix: [
      user("Adiciona Pix no checkout. O QR code expira em 15 minutos e o pedido só confirma quando o webhook chegar."),
      agent("Comecei pela cobrança, como está no plano que você aprovou. A rota nova gera o QR code e guarda no pedido o horário em que ele expira."),
      tools([
        ...READS.map((p, i) => call(`r${i}`, "read", p)),
        call("e1", "edit", "components/checkout/PixPayment.tsx", "done", 61, 0),
        call("e2", "edit", "app/api/pix/route.ts", "done", 74, 0),
        call("e3", "edit", "lib/pedidos/expiracao.ts", "done", 38, 0),
        call("e4", "edit", "lib/pagamentos/webhook.ts", "done", 13, 22),
        call("c1", "command", "pnpm test checkout"),
      ]),
      agent("Falta a tela. Ela vai mostrar o QR code com a contagem regressiva e mudar para pago sem recarregar a página."),
      user("Coloca também um botão para copiar o código."),
      tools([call("e5", "edit", "PixPayment.tsx", "running")]),
    ],
    filtro: [
      user("Quero filtrar a busca por faixa de preço, sem deixar a página mais lenta."),
      agent("O índice de produtos já tem o preço, então dá para filtrar sem consulta nova ao banco."),
      { type: "plan", plan: PLAN_FILTRO },
    ],
    cupom: [
      user("O cupom precisa valer só para algumas categorias."),
      agent("Estou vendo onde o desconto é calculado hoje, para descobrir o que muda se ele depender da categoria."),
      tools([call("r1", "read", "lib/descontos", "running")]),
    ],
    next: [
      user("Atualiza o Next.js para a versão estável mais recente."),
      agent("Atualizado. Dois componentes usavam uma API antiga de imagens e foram ajustados. O PR 181 já está na main."),
    ],
    limite: [
      user("Bloqueia o cartão depois de 5 tentativas recusadas em 10 minutos."),
      agent("A pesquisa achou um contador no Redis que já serve para isso. Vou montar o plano em cima dele."),
    ],
    webhook: [
      user("Alguns estornos entram duas vezes. Descobre por quê e corrige."),
      agent("A primeira revisão achou um caso sem teste: dois webhooks no mesmo segundo. A tarefa voltou para Implementation e agora está na segunda revisão."),
      tools([call("r1", "read", "webhook.py", "running")]),
    ],
    repasse: [
      user("Renomeia a tabela repasse para transferencia."),
      agent("A migração parou porque uma view de relatório usa a tabela antiga. Posso recriar a view na mesma migração, ou deixar a tabela como está. Qual prefere?"),
      { type: "error", message: "A migração parou: a view relatorio_mensal depende da tabela." },
    ],
    boleto: [user("Escreve os testes que faltam no módulo de boletos.")],
    login: [
      user("A tela de login demora para abrir no Android. Acha o motivo e corrige."),
      agent("O app carregava a lista inteira de países antes de desenhar a tela. Agora ela só carrega quando a pessoa toca no campo de telefone."),
      tools([
        call("e1", "edit", "src/telas/Login.tsx", "done", 6, 64),
        call("e2", "edit", "src/telas/CampoTelefone.tsx", "done", 22, 3),
        call("e3", "edit", "src/telas/Login.test.tsx", "done", 13, 0),
        call("c1", "command", "pnpm test"),
        call("c2", "command", "gh pr create --base main"),
      ]),
      agent("A revisão terminou sem pendências. Falta você olhar o PR e mesclar."),
    ],
    bancos: [
      user("Conecta as contas dos clientes pelo Pluggy e sincroniza os extratos."),
      agent("A revisão voltou a tarefa três vezes. Na última, ela disse que o código está certo, mas pediu um teste para o token expirado e a tradução da mensagem de erro."),
    ],
    notif: [user("Avisa o cliente quando o pedido sair para entrega.")],
  };
}

export function items(now: number): Item[] {
  return Object.entries(conversations()).flatMap(([threadId, bodies]) =>
    bodies.map((body, i): Item => ({ id: `${threadId}-${i + 1}`, threadId, seq: i + 1, createdAt: now - (bodies.length - i) * MIN, body })),
  );
}

// ---- git, files, terminal
export const PIX_FILES = [
  { path: "components/checkout/PixPayment.tsx", change: "added", added: 61, removed: 0, diff: ["+export function PixPayment({ pedido }) {", "+  const resta = useContagem(pedido.expiraEm)", "+  if (pedido.pago) return <Pago />", "+  return (", "+    <QrCode valor={pedido.pix} />", "+  )", "+}"] },
  { path: "app/api/pix/route.ts", change: "added", added: 74, removed: 0, diff: ["+export async function POST(req) {", "+  const { pedidoId } = await req.json()", "+  const pix = await criarCobranca(pedidoId)", "+  return Response.json(pix)", "+}"] },
  { path: "lib/pedidos/expiracao.ts", change: "added", added: 38, removed: 0, diff: ["+const MINUTOS = 15", "+", "+export const expiraEm = (criado) =>", "+  addMinutes(criado, MINUTOS)"] },
  { path: "lib/pagamentos/webhook.ts", change: "modified", added: 13, removed: 22, diff: [" export async function aoReceber(evento) {", "-  await confirmar(evento.pedido)", '+  if (evento.tipo === "pix.pago") {', "+    await confirmar(evento.pedido)", "+  }", " }"] },
] as const satisfies readonly { path: string; change: ChangedFile["change"]; added: number; removed: number; diff: readonly string[] }[];

export const LOGIN_DIFF = [" export function Login() {", "-  const paises = usePaises()", "-  const padrao = paises.find(", "-    (p) => p.codigo === regiao)", "-  if (!paises) return <Carregando />", "+  const padrao = paisDaRegiao(regiao)", " ", "   return (", "     <Formulario>", "-      <CampoTelefone paises={paises} />", "+      <CampoTelefone padrao={padrao} />"];

export function diffLines(lines: readonly string[]): DiffLine[] {
  return lines.map((l) => ({ kind: l[0] === "+" ? "added" : l[0] === "-" ? "removed" : "context", text: l.slice(1) }));
}

/** Folder contents, in the order the prototype draws them. */
export const TREE: Record<string, string[]> = {
  "": ["app/", "components/", "lib/", "scripts/", "package.json", "pnpm-lock.yaml", "tsconfig.json", "Dockerfile", ".env.example", ".gitignore", "README.md"],
  app: ["api/", "checkout/"],
  "app/api": ["pix/"],
  "app/api/pix": ["route.ts"],
  "app/checkout": ["page.tsx"],
  components: ["checkout/"],
  "components/checkout": ["Resumo.tsx", "PixPayment.tsx", "estilo.css", "qr.svg"],
  lib: ["pagamentos/", "pedidos/"],
  "lib/pagamentos": ["webhook.ts"],
  "lib/pedidos": ["expiracao.ts"],
  scripts: ["seed.py", "deploy.sh", "schema.sql", "limpar.go", "Exportar.kt", "config.toml", "notas.txt"],
};

export const TERMINAL: Record<string, readonly (readonly [string, boolean])[]> = {
  pix: [["$ pnpm test checkout", true], ["", false], [" ✓ lib/pedidos/expiracao.test.ts (6)", false], [" ✓ lib/pagamentos/webhook.test.ts (9)", false], [" ✓ app/api/pix/route.test.ts (8)", false], ["", false], [" Tests  23 passed (23)", false], [" Time   3.41s", false], ["", false], ["$ git status --short", true], [" M lib/pagamentos/webhook.ts", false], ["?? app/api/pix/", false], ["?? components/checkout/PixPayment.tsx", false], ["?? lib/pedidos/expiracao.ts", false]],
  filtro: [["$ rg -l \"preco\" lib/busca", true], ["lib/busca/consulta.ts", false], ["lib/busca/indice.ts", false], ["", false], ["$ git branch --show-current", true], ["apex/filtro-preco", false]],
};
