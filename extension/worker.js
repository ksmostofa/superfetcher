// Hands links to Superfetcher. If anything goes wrong, the browser's own
// download carries on: it is cancelled only once Superfetcher has accepted it.
const HOST = 'com.superfetcher.app', BIG = 10_000_000;

const ask = message => new Promise((yes, no) => chrome.runtime.sendNativeMessage(HOST, message, r =>
  chrome.runtime.lastError ? no(new Error(chrome.runtime.lastError.message)) : r?.ok ? yes(r) : no(new Error(r?.error || 'No answer'))));

function flash(text, good) {
  chrome.action.setBadgeBackgroundColor({ color: good ? '#1c7a3f' : '#c02b2b' });
  chrome.action.setBadgeText({ text });
  setTimeout(() => chrome.action.setBadgeText({ text: '' }), 2500);
}

async function hand(url, { referrer, name } = {}) {
  const headers = { 'User-Agent': navigator.userAgent };
  if (referrer) headers.Referer = referrer;
  if (/^https?:/.test(url)) {
    const jar = await chrome.cookies.getAll({ url }).catch(() => []);
    if (jar.length) headers.Cookie = jar.map(c => `${c.name}=${c.value}`).join('; ');
  }
  return ask({ add: [{ url, headers, name }] });
}

async function send(url, more) {
  try { await hand(url, more); flash('✓', true) }
  catch (e) { flash('!', false); chrome.action.setTitle({ title: 'Superfetcher did not answer. Run: superfetcher browser\n' + e.message }) }
}

chrome.runtime.onInstalled.addListener(async () => {
  const { take = true } = await chrome.storage.local.get('take');
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({ id: 'link', title: 'Download with Superfetcher', contexts: ['link'] });
    chrome.contextMenus.create({ id: 'media', title: 'Download with Superfetcher', contexts: ['video', 'audio', 'image'] });
    chrome.contextMenus.create({ id: 'take', title: 'Send downloads over 10 MB to Superfetcher', type: 'checkbox', checked: take, contexts: ['action'] });
  });
});

chrome.contextMenus.onClicked.addListener((i, tab) => {
  if (i.menuItemId === 'take') return chrome.storage.local.set({ take: i.checked });
  // Players often hold a blob the page made up; then the page itself is the way in.
  const direct = i.menuItemId === 'link' ? i.linkUrl : i.srcUrl;
  send(/^(https?|magnet):/.test(direct || '') ? direct : i.pageUrl, { referrer: i.pageUrl });
});

chrome.action.onClicked.addListener(tab => /^https?:/.test(tab.url || '') && send(tab.url));

chrome.downloads.onChanged.addListener(() => {}); // keeps the worker awake while a download is handed over
chrome.downloads.onCreated.addListener(async d => {
  const { take = true } = await chrome.storage.local.get('take');
  const url = d.finalUrl || d.url, first = d.url;
  if (!take || d.state !== 'in_progress' || d.byExtensionId || !/^https?:/.test(url)) return;
  // The size is often known only a moment later.
  let size = d.totalBytes;
  for (let i = 0; i < 10 && size <= 0; i++) {
    await new Promise(r => setTimeout(r, 150));
    [d] = await chrome.downloads.search({ id: d.id });
    if (!d || d.state !== 'in_progress') return;
    size = d.totalBytes;
  }
  if (size < BIG) return;
  await chrome.downloads.pause(d.id).catch(() => {});
  try {
    await hand(first, { referrer: d.referrer, name: d.filename.split(/[\\/]/).pop() });
    await chrome.downloads.cancel(d.id);
    await chrome.downloads.erase({ id: d.id });
    flash('✓', true);
  } catch { await chrome.downloads.resume(d.id).catch(() => {}) }
});
