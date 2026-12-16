// French interface strings, keyed by the English text. One part per screen group.
import { checklists } from "./checklists";
import { core } from "./core";
import { home } from "./home";
import { live } from "./live";
import { recordings } from "./recordings";
import { settings } from "./settings";
import { workflow } from "./workflow";

export const fr: Record<string, string> = { ...core, ...checklists, ...home, ...recordings, ...live, ...settings, ...workflow };
