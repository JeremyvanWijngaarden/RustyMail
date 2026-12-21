// Calls an Outlook REST URL with a token from Outlook Web's own MSAL cache. The token never leaves the page.
(async () => {
  const {method, url, headers, body} = __REQUEST__;
  const acquire = await (__ACQUIRER__)({marginMs: 120000, forceRefresh: false, nestedApp: null, tenant: null});
  const {token, refreshError} = await acquire('https://outlook.office.com', '.default');
  if (!token) return {error: refreshError || 'no token in the Outlook Web cache'};
  // A string body is XML (Autodiscover); anything else goes as JSON.
  const xml = typeof body === 'string';
  const sent = body == null ? {} : {'Content-Type': xml ? 'text/xml; charset=utf-8' : 'application/json'};
  const response = await fetch(url, {
    method,
    headers: {Accept: 'application/json', ...headers, ...sent, Authorization: 'Bearer ' + token},
    body: body == null ? undefined : xml ? body : JSON.stringify(body),
  });
  const text = await response.text();
  let answer = null;
  try { answer = JSON.parse(text); } catch (error) { answer = text || null; }
  return {status: response.status, body: answer};
})()
