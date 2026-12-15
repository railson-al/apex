import ReactMarkdown, { type Components } from "react-markdown";

const components: Components = {
  // Links da web: o shell Tauri intercepta a navegação e abre no navegador do sistema.
  // Os demais (ex.: `src/main.rs`) recarregariam o app, então viram texto.
  a: ({ href, children }) =>
    /^(https?:|mailto:)/i.test(href ?? "") ? <a href={href}>{children}</a> : <span title={href}>{children}</span>,
};

export function Markdown({ children }: { children: string }) {
  return <ReactMarkdown components={components}>{children}</ReactMarkdown>;
}
