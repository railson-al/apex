import type { en } from "../en";
import type { Msg } from "../schema";
import { board } from "./board";
import { common } from "./common";
import { settings } from "./settings";
import { threads } from "./threads";

export const ptBR: Record<keyof typeof en, Msg> = { ...common, ...threads, ...board, ...settings };
