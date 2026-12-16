import { Icon, isIconName, projectInk } from "../common/Icon";
import type { Project } from "../../lib/protocol";

/** Ícone do projeto (pasta por padrão) na cor escolhida. */
export function ProjectIcon({ project, size = 16 }: { project: Pick<Project, "icon" | "color">; size?: number }) {
  return <Icon name={isIconName(project.icon) ? project.icon : "folder"} color={project.color ? projectInk(project.color) : "var(--content-tertiary)"} size={size} />;
}
