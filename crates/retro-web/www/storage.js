const DATABASE = "retro";
const STORE = "memory";
const VERSION = 1;

export async function openStorage() {
  const database = await request(indexedDB.open(DATABASE, VERSION), (opening) => {
    opening.onupgradeneeded = () => opening.result.createObjectStore(STORE);
  });
  return {
    read: (key) => request(database.transaction(STORE).objectStore(STORE).get(key)),
    write: (key, bytes) =>
      request(database.transaction(STORE, "readwrite").objectStore(STORE).put(bytes, key)),
  };
}

function request(pending, prepare = () => {}) {
  prepare(pending);
  return new Promise((resolve, reject) => {
    pending.onsuccess = () => resolve(pending.result);
    pending.onerror = () => reject(pending.error);
  });
}
