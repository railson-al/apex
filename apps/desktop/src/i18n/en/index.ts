import { board } from "./board";
import { common } from "./common";
import { settings } from "./settings";
import { threads } from "./threads";

export const en = { ...common, ...threads, ...board, ...settings };
