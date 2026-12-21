import { useToast } from "../toast";

/** Renders the current toast (see `showToast`). Mount once, inside the app root. */
export function Toaster() {
  const message = useToast();
  return message ? <div className="toast rise" role="status">{message}</div> : null;
}
