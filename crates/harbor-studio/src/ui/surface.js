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

function desktopStyleName(style) {
  if (style === 'smooth') return uiText('Smooth 分区', 'Smooth 分區', 'Smooth');
  if (style === 'macos') return uiText('macOS 经典', 'macOS 經典', 'macOS Classic');
  return uiText('海港融合', '海港融合', 'Harbor Fusion');
}

function dockReflectionVisible(state) {
  return (state?.desktopStyle || 'fusion') === 'fusion' && state?.dock?.reflection !== false;
}

function matchesOrganizerQuery(item, query) {
  return (item.name || '').toLowerCase().includes(query) || (item.extension || '').toLowerCase().includes(query);
}

function organizerIconLoader(root, fetchIcons, fallback) {
  const slots = new WeakMap();
  const previews = new Set();
  const waiting = new Set();
  const recent = new Map();
  let busy = false, closed = false;

  function show(slot, url) {
    if (!url || !slot.visible || !slot.node.isConnected || slot.image) return;
    const image = new Image();
    image.alt = '';
    image.draggable = false;
    image.src = url;
    if (fallback) slot.node.replaceChildren(image);
    else slot.node.append(image);
    slot.image = image;
  }

  async function load() {
    if (busy || closed || document.hidden) return;
    const batch = new Map();
    for (const slot of waiting) {
      waiting.delete(slot);
      if (!slot.visible || !slot.node.isConnected) continue;
      if (recent.has(slot.path)) {
        show(slot, recent.get(slot.path));
        continue;
      }
      if (!batch.has(slot.path)) batch.set(slot.path, []);
      batch.get(slot.path).push(slot);
      if (batch.size === 24) break;
    }
    if (!batch.size) return;
    busy = true;
    const paths = Array.from(batch.keys());
    const result = await fetchIcons(paths);
    if (closed) return;
    busy = false;
    if (result.ok) paths.forEach((path, index) => {
      const url = result.icons[result.indices[index]];
      if (!url) return;
      recent.set(path, url);
      if (recent.size > 96) recent.delete(recent.keys().next().value);
      for (const slot of batch.get(path)) show(slot, url);
    });
    if (waiting.size) load();
  }

  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      const slot = slots.get(entry.target);
      if (!slot || closed) continue;
      slot.visible = entry.isIntersecting;
      if (slot.visible) {
        if (fallback && !slot.node.firstChild) slot.node.innerHTML = fallback(slot.category);
        waiting.add(slot);
      } else {
        waiting.delete(slot);
        if (fallback) slot.node.replaceChildren();
        else slot.image?.remove();
        slot.image = null;
      }
    }
    load();
  }, {root, rootMargin: '160px 0px'});
  document.addEventListener('visibilitychange', load);
  return {
    observe(target, node, path, category) {
      slots.set(target, {node, path, category});
      observer.observe(target);
    },
    replacePreviews(nodes) {
      for (const target of previews) {
        observer.unobserve(target);
        waiting.delete(slots.get(target));
        slots.delete(target);
      }
      previews.clear();
      for (const node of nodes) {
        previews.add(node);
        this.observe(node, node, node.dataset.previewPath);
      }
    },
    close() {
      closed = true;
      observer.disconnect();
      document.removeEventListener('visibilitychange', load);
      previews.clear();
      waiting.clear();
      recent.clear();
    },
  };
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

function organizerDialog(title, content) {
  const dialog = document.createElement('dialog');
  dialog.className = 'org-dialog';
  dialog.setAttribute('aria-labelledby', 'orgDialogTitle');
  dialog.innerHTML = `<strong id="orgDialogTitle"></strong>${content}
    <div id="orgDialogError" role="alert"></div>
    <div class="org-dialog-actions">
      <button class="action-pill pill-btn" data-org-cancel>取消</button>
    </div>`;
  dialog.querySelector('#orgDialogTitle').textContent = title;
  dialog.querySelector('[data-org-cancel]').onclick = () => dialog.close();
  dialog.onkeydown = event => event.stopPropagation();
  dialog.onclose = () => dialog.remove();
  dialog.onclick = event => {
    if (event.target !== dialog) return;
    const bounds = dialog.getBoundingClientRect();
    if (event.clientX < bounds.left || event.clientX > bounds.right ||
        event.clientY < bounds.top || event.clientY > bounds.bottom) dialog.close();
  };
  document.body.append(dialog);
  return dialog;
}

function renameOrganizerBox(box, rpc, notify) {
  if (!box || document.querySelector('.org-dialog[open]')) return;
  const dialog = organizerDialog('重命名收纳盒',
    '<input class="mini-search txt-in" id="orgRenameInput" aria-label="新名称" placeholder="1 至 24 个字符" />');
  const input = dialog.querySelector('input');
  const error = dialog.querySelector('#orgDialogError');
  const save = document.createElement('button');
  save.className = 'action-pill pill-btn primary';
  save.id = 'orgRenameSave';
  save.textContent = '保存';
  dialog.querySelector('.org-dialog-actions').append(save);
  input.value = box.title;
  save.onclick = async () => {
    const title = input.value.trim();
    if (title === box.title) return dialog.close();
    if (!title || Array.from(title).length > 24) {
      error.textContent = '请输入 1 至 24 个字符';
      return input.focus();
    }
    save.disabled = true;
    const result = await rpc('updateOrganizerBox', {id: box.id, title});
    if (!result.ok) {
      error.textContent = result.error || '保存失败，请重试';
      save.disabled = false;
      return input.focus();
    }
    dialog.close();
    notify(`已改名为「${title}」`);
  };
  bindOrganizerInput(input, () => { error.textContent = ''; }, () => save.click());
  dialog.showModal();
  input.select();
}

function bindOrganizerDrop(enabled, rpc, notify, selected, onAssigned) {
  const itemType = 'application/x-harbor-organizer-item';
  let source = null;
  let order = null;
  let scroll = null;
  let highlighted = null;
  let marker = '';
  let hoverTimeout;
  function highlight(target, nextMarker = 'org-drop-here') {
    clearTimeout(hoverTimeout);
    if (target && !source) hoverTimeout = setTimeout(() => highlight(null), 800);
    if (highlighted === target && marker === nextMarker) return;
    highlighted?.classList.remove(marker);
    highlighted = target;
    marker = nextMarker;
    highlighted?.classList.add(marker);
  }
  function stopScroll() {
    if (scroll) cancelAnimationFrame(scroll.frame);
    scroll = null;
  }
  function finish() {
    stopScroll();
    source?.classList.remove('org-dragging');
    source = null;
    order = null;
    highlight(null);
  }
  document.addEventListener('dragstart', event => {
    if (!enabled()) return;
    finish();
    source = event.target.closest('[data-org-path]');
    if (!source) return;
    const group = source.parentElement;
    if (group.hasAttribute('data-org-order')) {
      const items = Array.from(group.children);
      order = {group, items, from: items.indexOf(source), list: group.classList.contains('org-list')};
      source.classList.add('org-dragging');
    }
    const path = source.dataset.orgPath;
    const paths = selected?.has(path) ? Array.from(selected) : [path];
    event.dataTransfer.effectAllowed = order ? 'copyMove' : 'copy';
    event.dataTransfer.setData(itemType, JSON.stringify(paths));
  });
  function targetFor(event) {
    const types = event.dataTransfer.types;
    if (!types.includes('Files') && !types.includes(itemType)) return null;
    const target = event.target.closest('[data-org-target]');
    return order && target?.dataset.orgTarget === order.group.dataset.orgOrder ? null : target;
  }
  function placement({clientX, clientY}) {
    if (!order || !source?.isConnected) return null;
    const {group, items, from, list} = order;
    const hit = document.elementFromPoint(clientX, clientY);
    if (!group.contains(hit)) return null;
    let target = hit.closest('[data-org-path]');
    if (!target) {
      target = items.find(item => {
        const bounds = item.getBoundingClientRect();
        return clientY < bounds.top || (clientY <= bounds.bottom && (list || clientX <= bounds.right));
      }) || items.at(-1);
    }
    const bounds = target.getBoundingClientRect();
    const index = items.indexOf(target);
    const fraction = list ? (clientY - bounds.top) / bounds.height : (clientX - bounds.left) / bounds.width;
    const after = clientY > bounds.bottom || (clientY >= bounds.top && fraction > (index > from ? 0.4 : 0.6));
    const to = target === source ? from : index + Number(after) - Number(index > from);
    return {items, from, to, target, after};
  }
  function showMove(move) {
    highlight(move.to === move.from ? null : move.target, move.after ? 'org-insert-after' : 'org-insert-before');
  }
  function edgeSpeed(group, clientY) {
    const bounds = group.getBoundingClientRect();
    const margin = Math.min(36, bounds.height / 3);
    const top = clientY - bounds.top;
    const bottom = bounds.bottom - clientY;
    if (top < margin && group.scrollTop > 0) return -840 * (1 - top / margin);
    if (bottom < margin && group.scrollTop + group.clientHeight < group.scrollHeight - 0.5) {
      return 840 * (1 - bottom / margin);
    }
    return 0;
  }
  function scrollStep(now) {
    if (!enabled() || !source?.isConnected || document.hidden) return finish();
    const {group} = order;
    const speed = edgeSpeed(group, scroll.clientY);
    if (!speed) return stopScroll();
    const elapsed = Math.min(50, Math.max(0, now - scroll.last));
    scroll.last = now;
    const next = group.scrollTop + scroll.remainder + speed * elapsed / 1000;
    group.scrollTop = next;
    scroll.remainder = next - group.scrollTop;
    const move = placement(scroll);
    if (!move) {
      stopScroll();
      return highlight(null);
    }
    showMove(move);
    scroll.frame = requestAnimationFrame(scrollStep);
  }
  function trackEdge({clientX, clientY}) {
    if (!edgeSpeed(order.group, clientY)) return stopScroll();
    if (!scroll) {
      scroll = {last: performance.now(), remainder: 0, frame: requestAnimationFrame(scrollStep)};
    }
    scroll.clientX = clientX;
    scroll.clientY = clientY;
  }
  function hover(event) {
    if (!enabled()) return;
    event.preventDefault();
    const move = event.dataTransfer.types.includes(itemType) && placement(event);
    if (move) {
      showMove(move);
      trackEdge(event);
      event.dataTransfer.dropEffect = 'move';
      return;
    }
    stopScroll();
    highlight(targetFor(event));
    event.dataTransfer.dropEffect = highlighted ? 'copy' : 'none';
  }
  document.addEventListener('dragenter', hover);
  document.addEventListener('dragover', hover);
  document.addEventListener('dragleave', event => {
    if (order?.group.contains(event.relatedTarget)) return;
    stopScroll();
    if (highlighted && !highlighted.contains(event.relatedTarget)) highlight(null);
  });
  document.addEventListener('dragend', finish);
  window.addEventListener('blur', finish);
  document.addEventListener('visibilitychange', () => { if (document.hidden) finish(); });
  document.addEventListener('keydown', event => {
    if (source && event.key === 'Escape' && !event.isComposing) finish();
  });
  document.addEventListener('drop', async event => {
    if (!enabled()) return finish();
    event.preventDefault();
    const internal = event.dataTransfer.types.includes(itemType);
    const move = internal && placement(event);
    const boxId = move ? order.group.dataset.orgOrder : targetFor(event)?.dataset.orgTarget;
    finish();
    if (!boxId) return;
    const files = Array.from(event.dataTransfer.files);
    if (move && !files.length) {
      const {items, from, to} = move;
      if (from === to) return;
      const visible = items.map(item => item.dataset.orgPath);
      const result = await rpc('moveOrganizerItem', {boxId, visible, from, to});
      if (result.error) notify(result.error);
      return;
    }
    let paths;
    if (!files.length) {
      try { paths = JSON.parse(event.dataTransfer.getData(itemType)); } catch { return; }
      if (!Array.isArray(paths) || !paths.length || !paths.every(path => typeof path === 'string')) return;
    }
    const result = files.length ? await rpc('dropOrganizerFiles', {boxId}, files)
      : await rpc('assignDesktopItemToBox', {boxId, paths});
    if (result.ok && paths) onAssigned?.(paths);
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
