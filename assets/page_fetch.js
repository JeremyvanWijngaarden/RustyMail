// GETs an Outlook REST URL with a token from Outlook Web's own MSAL cache. The token never leaves the page.
(async () => {
  const {url, headers} = __REQUEST__;
  const acquire = await (__ACQUIRER__)({marginMs: 120000, forceRefresh: false, nestedApp: null, tenant: null});
  const {token, refreshError} = await acquire('https://outlook.office.com', '.default');
  if (!token) return {error: refreshError || 'no token in the Outlook Web cache'};
  const response = await fetch(url, {headers: {...headers, Authorization: 'Bearer ' + token, Accept: 'application/json'}});
  let body = null;
  try { body = await response.json(); } catch (error) {}
  return {status: response.status, body};
})()
