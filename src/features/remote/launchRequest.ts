/** What Primula on the PC asks of the remote it opens: to pair with a ticket, and to play a game. */
export type LaunchRequest = {
  ticket: string | null;
  /** The name the remote is registered under when it pairs with the ticket. */
  name: string | null;
  gameId: string | null;
};

/** Reads the request from the fragment of the URL, which the browser does not send to the server. */
export function launchRequest(url: URL): LaunchRequest | null {
  const params = new URLSearchParams(url.hash.slice(1));
  const request = { ticket: params.get("ticket"), name: params.get("name"), gameId: params.get("game") };
  return request.ticket || request.gameId ? request : null;
}
