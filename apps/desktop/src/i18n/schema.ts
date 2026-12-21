/** A message is a string, or one string per plural category (Intl.PluralRules). `other` is required. */
export type Plural = {
  zero?: string;
  one?: string;
  two?: string;
  few?: string;
  many?: string;
  other: string;
};
export type Msg = string | Plural;
