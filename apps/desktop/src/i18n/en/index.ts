import { board } from "./board";
import { common } from "./common";
import { foot } from "./foot";
import { settings } from "./settings";
import { threads } from "./threads";

export const en = { ...common, ...foot, ...threads, ...board, ...settings };
