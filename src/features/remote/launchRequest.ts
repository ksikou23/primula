/** What Primula on the PC asks of the remote it opens: to pair with a ticket, and to play a game. */
export type LaunchRequest = {
  ticket: string | null;
  /** The name the remote is registered under when it pairs with the ticket. */
  name: string | null;
  gameId: string | null;
};

const PROTOCOL = "web+primula:";

/**
 * Reads the request from the URL: from its fragment when Primula opens the page itself, or from the `launch` query
 * when the installed app is opened through its protocol, which passes the protocol URL there.
 */
export function launchRequest(url: URL): LaunchRequest | null {
  let params: URLSearchParams;
  const launch = url.searchParams.get("launch");
  if (launch !== null) {
    if (!launch.startsWith(PROTOCOL)) return null;
    const query = launch.indexOf("?");
    params = new URLSearchParams(query < 0 ? "" : launch.slice(query + 1));
  } else {
    params = new URLSearchParams(url.hash.slice(1));
  }
  const request = { ticket: params.get("ticket"), name: params.get("name"), gameId: params.get("game") };
  return request.ticket || request.gameId ? request : null;
}
