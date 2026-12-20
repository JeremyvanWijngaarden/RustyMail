// Describes the MSAL token cache of the page without its secrets: which tokens Outlook Web holds.
(async () => {
  const unseal = __UNSEAL__;
  const describe = (entry) => ({
    type: entry.credentialType,
    clientId: entry.clientId,
    realm: entry.realm,
    scopes: entry.target,
    minutesLeft: entry.expiresOn ? Math.round((Number(entry.expiresOn) * 1000 - Date.now()) / 60000) : null,
  });
  const scan = async (storage) => {
    const plain = [];
    const sealed = [];
    for (let index = 0; index < storage.length; index++) {
      const key = storage.key(index);
      let entry;
      try { entry = JSON.parse(storage.getItem(key)); } catch (error) { continue; }
      if (!entry || typeof entry !== 'object') continue;
      if (entry.id && entry.nonce && entry.data) sealed.push([key, entry]);
      else if (entry.credentialType) plain.push(entry);
    }
    const opened = (await unseal(sealed, new Map())).map(([, entry]) => entry).filter((entry) => entry.credentialType);
    return {keys: storage.length, sealed: sealed.length, credentials: [...plain, ...opened].map(describe)};
  };
  let databases = [];
  try { databases = (await indexedDB.databases()).map((database) => database.name); } catch (error) {}
  return {
    page: location.origin + location.pathname,
    localStorage: await scan(localStorage),
    sessionStorage: await scan(sessionStorage),
    encryptionCookie: document.cookie.includes('msal.cache.encryption='),
    indexedDB: databases,
  };
})()
