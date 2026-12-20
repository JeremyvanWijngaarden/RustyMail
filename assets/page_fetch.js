// Calls an Outlook REST URL with a token from Outlook Web's own MSAL cache. The token never leaves the page.
(async () => {
  const {method, url, headers, body} = __REQUEST__;
  const acquire = await (__ACQUIRER__)({marginMs: 120000, forceRefresh: false, nestedApp: null, tenant: null});
  const {token, refreshError} = await acquire('https://outlook.office.com', '.default');
  if (!token) return {error: refreshError || 'no token in the Outlook Web cache'};
  const sent = body == null ? {} : {'Content-Type': 'application/json'};
  const response = await fetch(url, {
    method,
    headers: {...headers, ...sent, Authorization: 'Bearer ' + token, Accept: 'application/json'},
    body: body == null ? undefined : JSON.stringify(body),
  });
  let answer = null;
  try { answer = await response.json(); } catch (error) {}
  return {status: response.status, body: answer};
})()
