function setUiLanguage(language) {
  document.documentElement.lang = ['zh-TW', 'en'].includes(language) ? language : 'zh-CN';
}

function uiText(simplified, traditional, english) {
  const language = document.documentElement.lang;
  return language === 'en' ? english : language === 'zh-TW' ? traditional : simplified;
}

function topSurface(state) {
  const mac = state?.desktopStyle === 'macos';
  return {
    mac,
    action: mac ? 'toggleMenuBar' : 'toggleActivityIsland',
    enabled: mac ? !!(state.menuBar?.enabled ?? state.menuBar?.running) : !!state?.activityIsland?.running,
    running: mac ? !!state.menuBar?.running : !!state?.activityIsland?.running,
    title: mac ? uiText('顶部状态栏', '頂部狀態列', 'Menu Bar') : uiText('灵动岛', '動態島', 'Island'),
  };
}

function dockReflectionVisible(state) {
  return state?.desktopStyle !== 'macos' && state?.dock?.reflection !== false;
}

function matchesOrganizerQuery(item, query) {
  return (item.name || '').toLowerCase().includes(query) || (item.extension || '').toLowerCase().includes(query);
}

function bindOrganizerInput(input, commit, submit) {
  let composing = false;
  input.addEventListener('compositionstart', () => { composing = true; });
  input.addEventListener('compositionend', () => { composing = false; commit(input.value); });
  input.addEventListener('input', event => {
    if (!composing && !event.isComposing) commit(input.value);
  });
  if (submit) input.addEventListener('keydown', event => {
    if (composing || event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Enter') submit();
  });
}

function bindOrganizerDrop(enabled, rpc, notify) {
  const itemType = 'application/x-harbor-organizer-item';
  let source = null;
  let highlighted = null;
  let hoverTimeout;
  function highlight(target) {
    clearTimeout(hoverTimeout);
    if (target) hoverTimeout = setTimeout(() => highlight(null), 800);
    if (highlighted === target) return;
    highlighted?.classList.remove('org-drop-here');
    highlighted = target;
    highlighted?.classList.add('org-drop-here');
  }
  document.addEventListener('dragstart', event => {
    if (!enabled()) return;
    source = event.target.closest('[data-org-path]');
    if (!source) return;
    event.dataTransfer.effectAllowed = 'copy';
    event.dataTransfer.setData(itemType, '1');
  });
  function targetFor(event) {
    const types = event.dataTransfer.types;
    if (!types.includes('Files') && !(source && types.includes(itemType))) return null;
    return event.target.closest('[data-org-target]');
  }
  function hover(event) {
    if (!enabled()) return;
    event.preventDefault();
    highlight(targetFor(event));
    event.dataTransfer.dropEffect = highlighted ? 'copy' : 'none';
  }
  document.addEventListener('dragenter', hover);
  document.addEventListener('dragover', hover);
  window.addEventListener('blur', () => highlight(null));
  document.addEventListener('dragleave', event => {
    if (highlighted && !highlighted.contains(event.relatedTarget)) highlight(null);
  });
  document.addEventListener('dragend', () => { source = null; highlight(null); });
  document.addEventListener('drop', async event => {
    if (!enabled()) return;
    event.preventDefault();
    const boxId = targetFor(event)?.dataset.orgTarget;
    const path = event.dataTransfer.types.includes(itemType) && source?.dataset.orgPath;
    source = null;
    highlight(null);
    if (!boxId) return;
    const files = Array.from(event.dataTransfer.files);
    if (!files.length && !path) return;
    const result = files.length ? await rpc('dropOrganizerFiles', {boxId}, files)
      : await rpc('assignDesktopItemToBox', {boxId, path});
    notify(result.error || result.toast);
  });
}

function sendOrganizerFiles(host, message, files, pending, id, resolve) {
  try {
    host.postMessageWithAdditionalObjects(message, files);
  } catch {
    pending.delete(id);
    resolve({ok:false, error:uiText('无法读取拖入的文件，请更新 WebView2 或从桌面整理列表添加',
      '無法讀取拖入的檔案，請更新 WebView2 或從桌面整理清單加入',
      'Unable to read dropped files. Update WebView2 or use the desktop organizer list.')});
  }
}

function memoryLabels(metrics) {
  const used = metrics.memoryUsedGb;
  const total = metrics.memoryTotalGb;
  if (!Number.isFinite(used) || !Number.isFinite(total) || total <= 0 || used < 0 || used > total) {
    return { memUsed:'--', memTotal:'--', memFree:'--', ratio:'--' };
  }
  return { memUsed:used.toFixed(1), memTotal:total.toFixed(1), memFree:(total-used).toFixed(1),
    ratio:`${used.toFixed(1)} / ${total.toFixed(1)} GB` };
}

function coreLabel(metrics) {
  return metrics.cpuLogicalCores && Number.isFinite(metrics.cpuActiveCores)
    ? `${metrics.cpuActiveCores.toFixed(1)}/${metrics.cpuLogicalCores} ${uiText('核','核','cores')}` : '';
}
