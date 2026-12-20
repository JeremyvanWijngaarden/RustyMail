// Tries to read the inbox with a token from the page's own MSAL cache. The token never leaves the page.
(async () => {
  const acquire = await (__ACQUIRER__)({marginMs: 120000, forceRefresh: false, nestedApp: null, tenant: null});
  const attempt = async (resource, scope, url, pick) => {
    const name = resource + '/' + scope;
    try {
      const {token, refreshError} = await acquire(resource, scope);
      if (!token) return {scope: name, error: refreshError || 'no token'};
      const response = await fetch(url, {headers: {Authorization: 'Bearer ' + token, Accept: 'application/json'}});
      let body = null;
      try { body = await response.json(); } catch (error) {}
      return {scope: name, status: response.status, error: body && body.error, messages: ((body && body.value) || []).map(pick)};
    } catch (error) {
      return {scope: name, error: String(error)};
    }
  };
  return [
    await attempt('https://graph.microsoft.com', 'Mail.Read',
      'https://graph.microsoft.com/v1.0/me/mailFolders/inbox/messages?$top=10&$select=subject,from,receivedDateTime',
      (m) => ({received: m.receivedDateTime, from: m.from && m.from.emailAddress.address, subject: m.subject})),
    await attempt('https://outlook.office.com', '.default',
      'https://outlook.office.com/api/v2.0/me/mailfolders/inbox/messages?$top=10&$select=Subject,From,ReceivedDateTime',
      (m) => ({received: m.ReceivedDateTime, from: m.From && m.From.EmailAddress.Address, subject: m.Subject})),
  ];
})()
