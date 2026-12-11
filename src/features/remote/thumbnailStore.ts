// Covers kept on this device, so that they show at once and are sent again only when they change.
// Failures are only logged: without the store, every cover is loaded from the PC.

const DATABASE = "primula.remote";
const STORE = "thumbnails";

function openDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

/** Runs one transaction. The database is opened each time, since iOS drops connections in the background. */
async function transact<T>(
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T | undefined> {
  if (typeof indexedDB === "undefined") return undefined;
  try {
    const database = await openDatabase();
    try {
      return await new Promise<T>((resolve, reject) => {
        const transaction = database.transaction(STORE, mode);
        const request = run(transaction.objectStore(STORE));
        transaction.oncomplete = () => resolve(request.result);
        transaction.onabort = () => reject(transaction.error);
      });
    } finally {
      database.close();
    }
  } catch (reason) {
    console.error("Failed to use the stored thumbnails:", reason);
    return undefined;
  }
}

export function readStoredThumbnail(gameId: string): Promise<unknown> {
  return transact<unknown>("readonly", (store) => store.get(gameId));
}

export async function storeThumbnail(gameId: string, thumbnail: object): Promise<void> {
  await transact("readwrite", (store) => store.put(thumbnail, gameId));
}

export async function removeStoredThumbnail(gameId: string): Promise<void> {
  await transact("readwrite", (store) => store.delete(gameId));
}

/** Removes the covers of games that are no longer listed. */
export async function retainStoredThumbnails(gameIds: ReadonlySet<string>): Promise<void> {
  const stored = await transact("readonly", (store) => store.getAllKeys());
  for (const key of stored ?? []) {
    if (typeof key === "string" && !gameIds.has(key)) await removeStoredThumbnail(key);
  }
}

export async function clearStoredThumbnails(): Promise<void> {
  await transact("readwrite", (store) => store.clear());
}
