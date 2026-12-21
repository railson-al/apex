import type { Account, AccountColor } from "../types";

/** Every color an account can have, in the order the picker shows them. */
export const ACCOUNT_COLORS: readonly AccountColor[] = ["red", "orange", "yellow", "green", "teal", "blue", "purple", "pink"];

/**
 * The small colored dot of an account. It is never the only signal: the nickname always sits
 * beside it, so it is hidden from assistive technology. An account with no color has no mark.
 */
export function AccountMark({ color }: { color: AccountColor | null }) {
  return color ? <span className="acct-mark" data-color={color} aria-hidden="true" /> : null;
}

/** The mark and nickname of an account the user gave a color to: a short tag for cards and headings. */
export function AccountTag({ account }: { account: Account | undefined }) {
  if (!account?.color) return null;
  return <span className="acct-tag" title={account.email ?? undefined}><AccountMark color={account.color} />{account.name}</span>;
}
