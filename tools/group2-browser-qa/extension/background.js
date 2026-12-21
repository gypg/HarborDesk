/* Native browser sessions, explicitly paired with one local Dock profile. */
'use strict';
const api = typeof browser === 'object' ? browser : chrome;
const firefox = typeof browser === 'object';
let busy = false;
let lastRequest = null;
let timer = null;
function invoke(object, name, ...args) {
  if (firefox) return object[name](...args);
  return new Promise((resolve, reject) => {
    object[name](...args, result => {
      const error = chrome.runtime.lastError;
      if (error) reject(new Error(error.message)); else resolve(result);
    });
  });
}
function valid(connection) {
  return connection && Number.isInteger(connection.port) && connection.port > 0 && connection.port < 65536 &&
    /^[0-9a-f]{32}$/.test(connection.token) && ['edge', 'chrome', 'firefox'].includes(connection.browser);
}
async function request(connection, path, data) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 2500);
  try {
    const response = await fetch(`http://127.0.0.1:${connection.port}${path}`, {
      method: data === undefined ? 'GET' : 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Harbor-Token': connection.token },
      body: data === undefined ? undefined : JSON.stringify(data),
      cache: 'no-store', credentials: 'omit', signal: controller.signal,
    });
    const value = await response.json();
    if (!response.ok) throw new Error(value.error || `HTTP ${response.status}`);
    return value;
  } finally { clearTimeout(timeout); }
}
function rows(sessions) {
  return sessions.flatMap(session => {
    const isWindow = !!session.window;
    const tab = session.tab || session.window?.tabs?.[0];
    const identity = session.tab?.sessionId || session.window?.sessionId;
    if (!tab || !identity || !tab.url || !/^(https?:\/\/|file:\/\/\/|edge:\/\/|chrome:\/\/|about:)/i.test(tab.url)) return [];
    return [{ session_id: String(identity), title: String(tab.title || tab.url).slice(0, 1024),
      url: String(tab.url), closed_at_ms: Math.floor((session.lastModified || 0) * 1000), window: isWindow }];
  }).slice(0, 25);
}
async function update() {
  if (busy) return;
  busy = true;
  try {
    const { connection } = await invoke(api.storage.local, 'get', 'connection');
    if (!valid(connection)) return;
    const sessions = await invoke(api.sessions, 'getRecentlyClosed', { maxResults: 25 });
    await request(connection, '/publish', { browser: connection.browser, tabs: rows(sessions) });
    const { restore } = await request(connection, '/poll');
    if (restore && restore.request_id !== lastRequest) {
      const saved = await invoke(api.storage.local, 'get', 'lastRestore');
      if (saved.lastRestore?.request_id === restore.request_id) {
        await request(connection, '/ack', saved.lastRestore);
        lastRequest = restore.request_id;
        return;
      }
      const current = await invoke(api.sessions, 'getRecentlyClosed', { maxResults: 25 });
      const found = rows(current).some(tab => tab.session_id === restore.session_id);
      let ack;
      try {
        if (!found) throw new Error('关闭会话已变化，浏览器没有此项');
        const restored = await invoke(api.sessions, 'restore', restore.session_id);
        ack = { request_id: restore.request_id, ok: !!(restored?.tab || restored?.window) };
        if (!ack.ok) ack.error = '浏览器未返回已恢复会话';
      } catch (error) { ack = { request_id: restore.request_id, ok: false, error: String(error.message || error) }; }
      lastRequest = restore.request_id;
      await invoke(api.storage.local, 'set', { lastRestore: ack });
      await request(connection, '/ack', ack);
      const after = await invoke(api.sessions, 'getRecentlyClosed', { maxResults: 25 });
      await request(connection, '/publish', { browser: connection.browser, tabs: rows(after) });
    }
    await invoke(api.storage.local, 'set', { status: '已连接此配置的原生浏览器会话', updated: Date.now() });
  } catch (error) {
    await invoke(api.storage.local, 'set', { status: String(error.message || error), updated: Date.now() });
  } finally { busy = false; }
}
function start() {
  if (timer) clearInterval(timer);
  timer = setInterval(update, 1000);
  update();
}
api.sessions.onChanged.addListener(update);
api.storage.onChanged.addListener((changes, area) => { if (area === 'local' && changes.connection) { lastRequest = null; start(); } });
api.runtime.onStartup.addListener(start);
api.runtime.onInstalled.addListener(start);
api.alarms.onAlarm.addListener(update);
api.alarms.create('harbor-session-heartbeat', { periodInMinutes: 0.5 });
api.action.onClicked.addListener(() => api.runtime.openOptionsPage());
start();
