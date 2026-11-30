const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];

const state = {
  view: "library",
  info: null,
  items: [],
  roots: [],
  lastScan: null,
  kinds: [],
  statuses: [],
  filter: "all",
  query: "",
  sort: "recent",
  selectedPath: null,
  scanning: false,
  bindingPath: null,
  auth: {
    providers: {},
    loading: false,
    error: null,
    request: 0,
  },
  accountOpen: false,
  accountProvider: "",
  modal: null,
  theme: localStorage.getItem("moe-koo-rs-theme") || "light",
};

const coverCache = new Map();
let coverObserver = null;
let searchTimer = null;

function invoke(command, args = {}) {
  return window.__TAURI__.core.invoke(command, args);
}

function escapeHtml(value) {
  return String(value ?? "").replace(/[&<>"']/g, (character) => ({
    "&": "&amp;",
    "<": "&lt;",
    ">": "&gt;",
    '"': "&quot;",
    "'": "&#039;",
  })[character]);
}

function icon(name, className = "") {
  return `<svg class="icon ${className}" aria-hidden="true"><use href="#i-${name}"></use></svg>`;
}

function hydrateIcons(root = document) {
  $$("[data-icon]", root).forEach((element) => {
    element.innerHTML = icon(element.dataset.icon);
  });
}

function metaName(meta) {
  return meta?.nameCn || meta?.name || "未命名条目";
}

function number(value) {
  return new Intl.NumberFormat("zh-CN").format(value || 0);
}

function sizeLabel(megabytes) {
  if (!megabytes) return "0 MB";
  return megabytes >= 1024 ? `${(megabytes / 1024).toFixed(1)} GB` : `${number(megabytes)} MB`;
}

function scanDate(timestamp) {
  if (!timestamp) return "尚未扫描";
  return new Date(timestamp * 1000).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function pathBasename(path) {
  return String(path || "").split(/[\\/]/).filter(Boolean).pop() || "收藏目录";
}

function toast(message, type = "success") {
  const region = $("#toast-region");
  const element = document.createElement("div");
  element.className = `toast ${type}`;
  element.innerHTML = `${icon(type === "error" ? "close" : "check")}<span>${escapeHtml(message)}</span>`;
  region.append(element);
  setTimeout(() => element.remove(), type === "error" ? 6500 : 3500);
}

function setBusy(button, busy) {
  if (!button) return;
  if (busy) {
    button.dataset.originalHtml = button.dataset.originalHtml || button.innerHTML;
    button.disabled = true;
    button.classList.add("spin");
    button.innerHTML = `${icon("refresh")}<span>处理中</span>`;
  } else {
    button.disabled = false;
    button.classList.remove("spin");
    if (button.dataset.originalHtml) button.innerHTML = button.dataset.originalHtml;
  }
}

function applyTheme() {
  document.documentElement.dataset.theme = state.theme;
  $$('[data-action="set-theme"]').forEach((button) => {
    const active = button.dataset.theme === state.theme;
    button.classList.toggle("active", active);
    button.setAttribute("aria-pressed", String(active));
  });
}

function renderAccountIndicator() {
  const button = $("#account-indicator");
  if (!button) return;
  const statuses = Object.values(state.auth.providers);
  const connected = statuses.filter((status) => status.state === "connected");
  const problems = statuses.filter((status) => ["error", "expired"].includes(status.state));
  const firstName = connected[0]?.user?.nickname || connected[0]?.user?.username;
  const title = state.auth.loading ? "检查登录状态" : firstName || (problems.length ? "账号需要处理" : "账号中心");
  const detail = state.auth.loading ? "正在验证模块账号" : connected.length ? `${connected.length} 个模块已连接` : problems.length ? `${problems.length} 个模块需重新登录` : "登录各模块账号";
  button.className = `account-indicator sidebar-account ${connected.length ? "connected" : ""} ${problems.length ? "invalid" : ""} ${state.auth.loading ? "checking" : ""}`;
  button.setAttribute("aria-label", `${title}，${detail}`);
  button.innerHTML = `<span class="account-indicator-avatar">${icon(state.auth.loading ? "clock" : connected.length ? "check" : "user")}</span><span class="account-indicator-copy"><strong>${escapeHtml(title)}</strong><span>${escapeHtml(detail)}</span></span>${icon("chevron-right")}`;
  hydrateIcons(button);
}

function renderShell() {
  if (state.info) {
    $("#app-version").textContent = `v${state.info.version}`;
  }
  const nav = $("#primary-nav");
  const moduleItems = window.MoeKooModules?.navItems?.() || [];
  nav.innerHTML = `
    <button class="nav-item ${state.view === "library" ? "active" : ""}" data-view="library"><span data-icon="library"></span><span>我的收藏</span><kbd>1</kbd></button>
    ${moduleItems.map((item) => `<button class="nav-item ${state.view === item.view ? "active" : ""}" data-view="${escapeHtml(item.view)}"><span data-icon="${escapeHtml(item.icon || "compass")}"></span><span>${escapeHtml(item.label)}</span>${item.shortcut ? `<kbd>${escapeHtml(item.shortcut)}</kbd>` : ""}</button>`).join("")}`;
  hydrateIcons(nav);
  hydrateIcons($(".sidebar"));
  applyTheme();
  renderAccountIndicator();
  renderAccountPanel();
}

const viewConfig = {
  library: ["YOUR COLLECTION", "我的收藏"],
};

function viewModule() {
  return window.MoeKooModules?.forView?.(state.view) || null;
}

function render(preserveScroll = true) {
  const root = $("#view-root");
  const scrollTop = preserveScroll ? root.scrollTop : 0;
  const module = viewModule();
  const [eyebrow, title] = module?.heading?.(state.view) || viewConfig[state.view] || ["MOEKOO RS", state.view];
  $("#view-eyebrow").textContent = eyebrow;
  $("#view-title").textContent = title;
  renderActions();
  if (module) root.innerHTML = module.renderHtml(state.view);
  else if (state.view === "library") root.innerHTML = libraryHtml();
  else root.innerHTML = "";
  hydrateIcons(root);
  observeCovers(root);
  module?.mount?.(state.view);
  root.scrollTop = scrollTop;
}

function renderActions() {
  const actions = $("#view-actions");
  const module = viewModule();
  if (module) actions.innerHTML = module.renderActions(state.view);
  else if (state.view === "library") {
    actions.innerHTML = `
      <button class="button" data-action="add-root">${icon("folder-plus")}<span>添加目录</span></button>
      <button class="button primary" data-action="scan" ${state.scanning ? "disabled" : ""}>${icon("refresh")}<span>${state.scanning ? "正在扫描" : "扫描收藏"}</span></button>`;
  } else actions.innerHTML = "";
  hydrateIcons(actions);
  const scan = $('[data-action="scan"]', actions);
  if (state.scanning && scan) scan.classList.add("spin");
}

function libraryHtml() {
  const totalFiles = state.items.reduce((sum, item) => sum + item.files, 0);
  const totalSize = state.items.reduce((sum, item) => sum + item.sizeMb, 0);
  const doing = state.items.filter((item) => item.status === "doing").length;
  const stats = `
    <section class="stats-row" aria-label="收藏统计">
      <div class="stat-card"><div class="stat-top"><span>收藏条目</span><span class="stat-icon">${icon("library")}</span></div><div class="stat-value">${number(state.items.length)}<small>项</small></div></div>
      <div class="stat-card"><div class="stat-top"><span>媒体文件</span><span class="stat-icon">${icon("play")}</span></div><div class="stat-value">${number(totalFiles)}<small>个</small></div></div>
      <div class="stat-card"><div class="stat-top"><span>正在进行</span><span class="stat-icon">${icon("clock")}</span></div><div class="stat-value">${number(doing)}<small>项</small></div></div>
      <div class="stat-card"><div class="stat-top"><span>本地体积</span><span class="stat-icon">${icon("folder")}</span></div><div class="stat-value">${totalSize >= 1024 ? (totalSize / 1024).toFixed(1) : number(totalSize)}<small>${totalSize >= 1024 ? "GB" : "MB"}</small></div></div>
    </section>`;

  const filters = [{ value: "all", label: "全部" }, ...state.kinds.map((kind) => ({ value: kind.value, label: kind.label }))]
    .map((filter) => {
      const count = filter.value === "all" ? state.items.length : state.items.filter((item) => item.kind === filter.value).length;
      return `<button class="filter-pill ${state.filter === filter.value ? "active" : ""}" data-action="filter" data-kind="${filter.value}">${filter.label}<span>${count}</span></button>`;
    }).join("");

  const toolbar = `
    <div class="library-toolbar">
      <div class="filter-pills">${filters}</div>
      <div class="toolbar-tools">
        <label class="search-field">${icon("search")}<input id="library-search" type="search" placeholder="搜索标题、标签或 Bangumi 条目" value="${escapeHtml(state.query)}" /></label>
        <select id="library-sort" class="select-field" aria-label="收藏排序">
          <option value="recent" ${state.sort === "recent" ? "selected" : ""}>最近添加</option>
          <option value="title" ${state.sort === "title" ? "selected" : ""}>标题名称</option>
          <option value="rating" ${state.sort === "rating" ? "selected" : ""}>我的评分</option>
          <option value="size" ${state.sort === "size" ? "selected" : ""}>本地体积</option>
        </select>
      </div>
    </div>`;

  const items = filteredItems();
  let content;
  if (!state.roots.length) {
    content = `<section class="empty-state">
      <div class="empty-illustration">${icon("folder")}</div>
      <h2>把喜欢的作品放进一个文件夹</h2>
      <p>添加收藏目录后，MoeKoo RS 会自动识别动画、书籍、音乐、游戏和表情包。你可以随时匹配 Bangumi 条目并记录进度。</p>
      <div class="category-guide"><span class="category-chip">动画</span><span class="category-chip">书籍</span><span class="category-chip">音乐</span><span class="category-chip">游戏</span><span class="category-chip">表情包</span></div>
      <button class="button primary" data-action="add-root">${icon("plus")}添加收藏目录</button>
    </section>`;
  } else if (!items.length) {
    content = `<section class="empty-state">
      <div class="empty-illustration">${icon("sparkles")}</div>
      <h2>${state.items.length ? "没有符合条件的收藏" : "收藏夹还是空的"}</h2>
      <p>${state.items.length ? "试试其他分类或搜索关键词。" : "将媒体文件放入已添加的目录，然后点击“扫描收藏”。空文件夹不会生成收藏条目。"}</p>
      ${state.items.length ? `<button class="button" data-action="clear-filter">清除筛选</button>` : `<button class="button primary" data-action="scan">${icon("refresh")}立即扫描</button>`}
    </section>`;
  } else {
    content = `<section class="collection-grid" aria-label="收藏列表">${items.map(localCard).join("")}</section>`;
  }

  return `${stats}${toolbar}<div class="library-layout"><div>${content}</div>${detailHtml()}</div>`;
}

function filteredItems() {
  const query = state.query.trim().toLocaleLowerCase();
  const items = state.items.filter((item) => {
    if (state.filter !== "all" && item.kind !== state.filter) return false;
    if (!query) return true;
    return [item.title, item.kindLabel, ...item.tags, item.meta ? metaName(item.meta) : "", item.meta?.name || ""]
      .join(" ").toLocaleLowerCase().includes(query);
  });
  items.sort((a, b) => {
    if (state.sort === "title") return a.title.localeCompare(b.title, "zh-CN");
    if (state.sort === "rating") return b.rating - a.rating || a.title.localeCompare(b.title, "zh-CN");
    if (state.sort === "size") return b.sizeMb - a.sizeMb || a.title.localeCompare(b.title, "zh-CN");
    return (b.added || "").localeCompare(a.added || "") || a.title.localeCompare(b.title, "zh-CN");
  });
  return items;
}

function posterImage(meta, title, overlay = "") {
  const fallbackLetter = escapeHtml(String(metaName(meta || { name: title })).trim().charAt(0).toUpperCase() || "B");
  return `<div class="poster"><div class="poster-fallback"><span>${fallbackLetter}</span></div>${meta?.image ? `<img alt="${escapeHtml(title)}" loading="lazy" data-cover-url="${escapeHtml(meta.image)}" />` : ""}<div class="poster-shade"></div>${overlay}</div>`;
}

function localCard(item) {
  const watched = item.watchedEpisodes.length;
  const percent = item.totalUnits ? Math.min(100, (watched / item.totalUnits) * 100) : 0;
  const badge = item.status !== "none" ? `<span class="poster-badge">${icon("play")}${item.statusLabel}</span>` : "";
  const progress = item.totalUnits && watched ? `<div class="poster-progress"><span style="width:${percent}%"></span></div>` : "";
  const score = item.meta?.score ? `<span class="score">${icon("star")}${item.meta.score.toFixed(1)}</span>` : item.rating ? `<span class="score">${icon("star")}${item.rating.toFixed(1)}</span>` : "";
  return `<article class="media-card ${state.selectedPath === item.path ? "selected" : ""}" tabindex="0" role="button" data-action="select-item" data-path="${escapeHtml(item.path)}" aria-label="查看 ${escapeHtml(item.title)}">
    ${posterImage(item.meta, item.title, `${badge}${progress}`)}
    <div class="media-info"><div class="media-title" title="${escapeHtml(item.title)}">${escapeHtml(item.title)}</div><div class="media-subtitle"><span>${item.kindLabel}</span><span class="dot"></span><span>${item.sizeLabel}</span>${score ? `<span class="dot"></span>${score}` : ""}</div></div>
  </article>`;
}

function detailHtml() {
  const item = state.items.find((entry) => entry.path === state.selectedPath);
  if (!item) {
    return `<aside class="detail-panel"><div class="detail-empty"><div class="detail-empty-icon">${icon("book")}</div><h3>选择一部收藏</h3><p>点击左侧封面，查看简介、Bangumi 信息和逐集观看进度。</p></div></aside>`;
  }
  const watched = item.watchedEpisodes.length;
  const percent = item.totalUnits ? Math.min(100, (watched / item.totalUnits) * 100) : 0;
  const stars = [1, 2, 3, 4, 5].map((star) => `<button class="star-button ${item.rating >= star * 2 ? "filled" : ""}" data-action="rating" data-value="${star * 2}" aria-label="评分 ${star * 2} 分">${icon("star")}</button>`).join("");
  const episodes = episodeButtons(item, false);
  const tags = [...new Set([...(item.meta?.tags || []), ...item.tags])].slice(0, 10);
  return `<aside class="detail-panel" aria-label="收藏详情">
    <div class="detail-hero">${item.meta?.image ? `<img alt="" data-cover-url="${escapeHtml(item.meta.image)}" />` : ""}</div>
    <div class="detail-heading">
      <div class="detail-cover">${item.meta?.image ? `<img alt="${escapeHtml(item.title)}" data-cover-url="${escapeHtml(item.meta.image)}" />` : `<div class="poster-fallback"><span>${escapeHtml(item.title.charAt(0))}</span></div>`}</div>
      <div class="detail-title-wrap"><div class="detail-kicker">${item.kindLabel}${item.meta?.score ? ` · Bangumi ${item.meta.score.toFixed(1)}` : ""}</div><h2>${escapeHtml(item.title)}</h2></div>
    </div>
    <div class="detail-body">
      <div class="detail-meta"><span>${item.sizeLabel}</span><span class="separator"></span><span>${item.files} 个文件</span>${item.meta?.date ? `<span class="separator"></span><span>${escapeHtml(item.meta.date)}</span>` : ""}</div>
      <p class="detail-path" title="${escapeHtml(item.path)}">${escapeHtml(item.path)}</p>
      <div class="detail-actions"><button class="button small" data-action="open-path" data-path="${escapeHtml(item.path)}">${icon("folder")}打开目录</button><button class="button small" data-action="bind-item" data-path="${escapeHtml(item.path)}">${icon("link")}${item.meta ? "更换匹配" : "搜索匹配"}</button></div>
      <section class="detail-section"><div class="detail-section-title"><span>我的评分</span><span>0 – 10</span></div><div class="rating-row">${stars}<span class="rating-value">${item.rating ? item.rating.toFixed(1) : "未评分"}</span></div></section>
      <section class="detail-section"><label class="detail-section-title" for="item-status"><span>收藏状态</span></label><select id="item-status" class="status-select" data-item-path="${escapeHtml(item.path)}">${statusOptions(item.status)}</select></section>
      <section class="detail-section"><div class="detail-section-title"><span>观看进度</span><span>${watched} / ${item.totalUnits || "—"} ${item.unitLabel}</span></div><div class="progress-track"><span style="width:${percent}%"></span></div>${episodes || `<p class="form-hint">扫描到 ${item.files} 个文件，暂无可编号的进度。</p>`}</section>
      ${item.meta ? `<section class="detail-section"><div class="detail-section-title"><span>Bangumi 条目</span><button class="button ghost small" data-action="open-subject-page" data-id="${item.meta.bgmId}">${icon("external")}网页</button></div><p class="detail-summary">${escapeHtml(item.meta.summary || "这个条目暂时没有简介。")}</p>${tags.length ? `<div class="tag-row" style="margin-top:9px">${tags.map((tag) => `<span class="tag">${escapeHtml(tag)}</span>`).join("")}</div>` : ""}<button class="button ghost small" style="margin-top:8px;padding-left:0" data-action="unbind-local" data-path="${escapeHtml(item.path)}">解除匹配</button></section>` : `<section class="detail-section"><div class="detail-section-title"><span>匹配 Bangumi</span></div><button class="button small" style="width:100%" data-action="match-local" data-path="${escapeHtml(item.path)}">${icon("sparkles")}按标题自动匹配</button><form class="bind-form" id="bind-form" data-path="${escapeHtml(item.path)}" style="margin-top:8px"><input name="subjectId" type="number" min="1" placeholder="或输入 Bangumi ID" aria-label="Bangumi ID" /><button class="button small" type="submit">绑定</button></form></section>`}
    </div>
  </aside>`;
}

function statusOptions(selected) {
  return state.statuses.map((status) => `<option value="${status.value}" ${status.value === selected ? "selected" : ""}>${status.label}</option>`).join("");
}

function episodeButtons(item, online = false) {
  if (online || !item.totalUnits) return "";
  const limit = Math.min(item.totalUnits, 500);
  const buttons = Array.from({ length: limit }, (_, index) => {
    const episode = index + 1;
    const watched = item.watchedEpisodes.includes(episode);
    return `<button class="episode-button ${watched ? "watched" : ""}" data-action="toggle-episode" data-episode="${episode}" data-total="${item.totalUnits}" title="${episode} ${item.unitLabel}${watched ? "（已看）" : ""}">${episode}</button>`;
  }).join("");
  return `<div class="episode-grid">${buttons}</div>${item.totalUnits > limit ? `<p class="form-hint">仅显示前 ${limit} ${item.unitLabel}，共 ${item.totalUnits} ${item.unitLabel}。</p>` : ""}`;
}

function onlineErrorBanner(error, action) {
  return `<div class="online-error">${icon("close")}<span>${escapeHtml(error)}</span><button class="button small" data-action="${action}">重试</button></div>`;
}

function skeletonGrid(count) {
  return `<div class="skeleton-grid">${Array.from({ length: count }, () => `<div class="skeleton-card"><div class="skeleton-poster"></div><div class="skeleton-line"></div><div class="skeleton-line short"></div></div>`).join("")}</div>`;
}

let asmrPlayRequest = 0;

function observeCovers(root = document) {
  const images = $$('img[data-cover-url]:not([data-observed])', root);
  if (!images.length) return;
  if (!("IntersectionObserver" in window)) {
    images.forEach(loadCover);
    return;
  }
  if (!coverObserver) {
    coverObserver = new IntersectionObserver((entries) => {
      entries.forEach((entry) => {
        if (!entry.isIntersecting) return;
        coverObserver.unobserve(entry.target);
        loadCover(entry.target);
      });
    }, { rootMargin: "250px" });
  }
  images.forEach((image) => {
    image.dataset.observed = "true";
    coverObserver.observe(image);
  });
}

async function loadCover(image) {
  const url = image.dataset.coverUrl;
  if (!url) return;
  try {
    let data = coverCache.get(url);
    if (!data) {
      data = invoke("cover", { url });
      coverCache.set(url, data);
    }
    const resolved = await data;
    coverCache.set(url, resolved);
    if (image.isConnected) {
      image.src = resolved;
      image.classList.add("loaded");
    }
  } catch {
    coverCache.delete(url);
    image.remove();
  }
}

function updateItem(updated) {
  const index = state.items.findIndex((item) => item.path === updated.path);
  if (index >= 0) state.items[index] = updated;
  else state.items.push(updated);
  state.selectedPath = updated.path;
}

async function switchView(view) {
  if (view !== "library" && !window.MoeKooModules?.hasView?.(view)) return;
  const previous = viewModule();
  previous?.deactivate?.(state.view);
  state.view = view;
  renderShell();
  render(false);
  const module = viewModule();
  if (module?.activate) void Promise.resolve(module.activate(view)).catch((error) => toast(error, "error"));
}

async function scanLibrary(button) {
  if (state.scanning) return;
  state.scanning = true;
  setBusy(button, true);
  renderActions();
  try {
    const result = await invoke("scan_library");
    state.items = result.items;
    state.roots = result.roots;
    state.lastScan = result.lastScan;
    if (state.selectedPath && !state.items.some((item) => item.path === state.selectedPath)) state.selectedPath = null;
    renderShell();
    render(false);
    toast(result.message);
  } catch (error) {
    toast(error, "error");
  } finally {
    state.scanning = false;
    setBusy(button, false);
    renderActions();
  }
}

function openModal(type, extra = {}) {
  window.MoeKooModules?.forModal?.(state.modal?.type)?.modalWillClose?.();
  state.modal = { type, ...extra };
  renderModal();
}

function closeModal() {
  const module = window.MoeKooModules?.forModal?.(state.modal?.type);
  state.modal = module?.modalWillClose?.() || null;
  if (state.modal) renderModal();
  else $("#modal-root").innerHTML = "";
}

function renderModal() {
  const root = $("#modal-root");
  if (!state.modal) {
    root.innerHTML = "";
    return;
  }
  if (state.modal.type === "settings") root.innerHTML = settingsModal();
  if (state.modal.type === "add-root") root.innerHTML = addRootModal();
  const module = window.MoeKooModules?.forModal?.(state.modal.type);
  module?.modalWillRender?.();
  if (module) root.innerHTML = module.modalHtml(state.modal.type);
  hydrateIcons(root);
  observeCovers(root);
  module?.modalDidRender?.(state.modal.type);
}

function renderAccountPanel() {
  const root = $("#account-root");
  if (!root) return;
  if (!state.accountOpen) {
    if (root.innerHTML) root.innerHTML = "";
    return;
  }
  const panel = $(".account-panel", root);
  if (!panel) {
    root.innerHTML = accountPanelHtml();
    hydrateIcons(root);
    observeCovers(root);
    return;
  }
  const body = $(".account-panel-body", panel);
  if (body) body.innerHTML = accountPanelBodyHtml();
  const refresh = $('[data-action="refresh-auth"]', panel);
  if (refresh) refresh.disabled = state.auth.loading;
  hydrateIcons(root);
  observeCovers(root);
}

function modalFrame(title, body, footer = "", small = false, className = "") {
  return `<div class="modal-backdrop" data-action="backdrop"><section class="modal ${small ? "small" : ""} ${className}" role="dialog" aria-modal="true" aria-label="${escapeHtml(title)}"><header class="modal-header"><h2>${escapeHtml(title)}</h2><button class="icon-button" data-action="close-modal" aria-label="关闭">${icon("close")}</button></header><div class="modal-body">${body}</div>${footer ? `<footer class="modal-footer">${footer}</footer>` : ""}</section></div>`;
}

const authStateLabels = {
  connected: "已连接",
  signed_out: "未登录",
  expired: "登录已失效",
  error: "状态异常",
};

function accountPanelBodyHtml() {
  const allProviders = window.MoeKooModules?.authProviders?.() || [];
  const focusedProvider = state.accountProvider || "";
  const providers = focusedProvider ? allProviders.filter((module) => module.auth.id === focusedProvider) : allProviders;
  const cards = providers.map((module) => {
    const auth = module.auth;
    const status = state.auth.providers[auth.id] || { provider: auth.id, state: "signed_out" };
    const stateLabel = state.auth.loading && !state.auth.providers[auth.id] ? "检查中" : authStateLabels[status.state] || "未知状态";
    return `<section class="auth-provider-card" id="auth-provider-${escapeHtml(auth.id)}">
      <header class="auth-provider-header"><span class="auth-provider-icon">${icon(auth.icon || "user")}</span><div class="auth-provider-heading"><h3>${escapeHtml(auth.label)}</h3><p>${escapeHtml(auth.description || "")}</p></div><span class="auth-connected ${["error", "expired"].includes(status.state) ? "invalid" : ""} ${state.auth.loading && !state.auth.providers[auth.id] ? "checking" : ""}">${stateLabel}</span></header>
      <div class="auth-capabilities">${(auth.capabilities || []).map((capability) => `<span>${icon("check")}${escapeHtml(capability)}</span>`).join("")}</div>
      ${auth.accountHtml?.(status) || ""}
    </section>`;
  }).join("");
  const intro = focusedProvider && providers.length === 1 ? `登录 ${escapeHtml(providers[0].auth.label)} 账号使用该模块独立的凭据，不会影响其他模块。` : "每个模块使用独立账号和凭据。登录一个模块不会影响其他模块；退出登录只删除该模块在本机保存的令牌。";
  return `<p class="settings-description">${intro}</p>${state.auth.error ? `<div class="auth-notice error">${icon("close")}<span class="auth-notice-copy">${escapeHtml(state.auth.error)}</span></div>` : ""}${cards || `<div class="empty-state"><h2>暂无可登录模块</h2></div>`}`;
}

function accountPanelHtml() {
  return `<div class="account-panel-backdrop" data-action="close-account-center"><aside class="account-panel" role="dialog" aria-modal="true" aria-labelledby="account-panel-title"><header class="account-panel-header"><div><span class="account-panel-eyebrow">ACCOUNT CENTER</span><h2 id="account-panel-title">账号与连接</h2></div><button class="icon-button" data-action="close-account-center" aria-label="关闭账号中心">${icon("close")}</button></header><div class="account-panel-body">${accountPanelBodyHtml()}</div><footer class="account-panel-footer"><span>${icon("key")}凭据仅保存在本机</span><button class="button primary" data-action="refresh-auth" ${state.auth.loading ? "disabled" : ""}>${icon("refresh")}刷新状态</button></footer></aside></div>`;
}

async function loadAuthCenter() {
  const request = ++state.auth.request;
  const providers = window.MoeKooModules?.authProviders?.() || [];
  state.auth.loading = true;
  state.auth.error = null;
  renderShell();
  renderAccountPanel();
  const results = await Promise.all(providers.map(async (module) => {
    try {
      return await module.auth.refresh();
    } catch (error) {
      return { provider: module.auth.id, state: "error", tokenStored: false, user: null, error: String(error), checkedAt: null };
    }
  }));
  if (request !== state.auth.request) return;
  results.forEach((status) => { state.auth.providers[status.provider] = status; });
  state.auth.loading = false;
  renderShell();
  renderAccountPanel();
  scrollToAccountProvider();
}

function scrollToAccountProvider() {
  const provider = state.accountProvider;
  if (!state.accountOpen || !provider) return;
  requestAnimationFrame(() =>
    $(`#auth-provider-${CSS.escape(provider)}`)?.scrollIntoView({
      block: "start",
    }),
  );
}

function updateAuthStatus(status) {
  state.auth.providers[status.provider] = status;
  state.auth.error = null;
  renderShell();
  renderAccountPanel();
}

function closeAccountCenter() {
  state.accountOpen = false;
  state.accountProvider = "";
  state.auth.request += 1;
  state.auth.loading = false;
  renderShell();
  renderAccountPanel();
}

function openAccountCenter(provider = "") {
  state.accountOpen = true;
  state.accountProvider = provider;
  renderShell();
  renderAccountPanel();
  void loadAuthCenter();
  if (provider) requestAnimationFrame(() => $(`#auth-provider-${CSS.escape(provider)}`)?.scrollIntoView({ block: "start" }));
}

function settingsModal() {
  const roots = state.roots.map((root) => `<div class="settings-root">${icon("folder")}<div class="settings-root-copy"><strong title="${escapeHtml(root)}">${escapeHtml(root)}</strong><span>${escapeHtml(pathBasename(root))}</span></div><button class="icon-button" data-action="remove-root" data-path="${escapeHtml(root)}" aria-label="移除 ${escapeHtml(pathBasename(root))}">${icon("trash")}</button></div>`).join("");
  const themeChoices = [
    { value: "light", label: "浅色", description: "明亮、清晰的日间界面", icon: "sun" },
    { value: "dark", label: "深色", description: "柔和、低干扰的夜间界面", icon: "moon" },
  ].map((choice) => `<button class="theme-choice ${state.theme === choice.value ? "active" : ""}" data-action="set-theme" data-theme="${choice.value}" aria-pressed="${state.theme === choice.value}"><span class="theme-choice-icon">${icon(choice.icon)}</span><span class="theme-choice-copy"><strong>${choice.label}</strong><span>${choice.description}</span></span><span class="theme-choice-check">${icon("check")}</span></button>`).join("");
  return modalFrame("设置", `
    <div class="settings-intro"><span class="settings-intro-icon">${icon("settings")}</span><div><strong>打造你的 MoeKoo</strong><p>管理界面外观、本地收藏目录与应用信息。</p></div></div>
    <section class="settings-section">
      <div class="settings-section-heading"><div><h3>外观</h3><p>主题选择会保存在本机，并在下次启动时恢复。</p></div></div>
      <div class="theme-choices" role="group" aria-label="界面主题">${themeChoices}</div>
    </section>
    <section class="settings-section">
      <div class="settings-section-heading"><div><h3>收藏目录</h3><p>扫描只读取这里列出的目录，移除目录不会删除收藏记录。</p></div><button class="button small" data-action="add-root">${icon("plus")}添加目录</button></div>
      <div class="settings-list">${roots || `<div class="settings-empty">${icon("folder")}<span>还没有收藏目录，添加后即可开始扫描。</span></div>`}</div>
    </section>
    <section class="settings-section settings-about">
      <div class="settings-section-heading"><div><h3>应用信息</h3><p>本地数据库与运行环境。</p></div><span class="settings-local-badge">${icon("check")}本地优先</span></div>
      <dl class="settings-info"><dt>数据库</dt><dd>${escapeHtml(state.info?.dbPath || "")}</dd><dt>上次扫描</dt><dd>${escapeHtml(scanDate(state.lastScan))}</dd><dt>版本</dt><dd>MoeKoo RS ${escapeHtml(state.info?.version || "")}</dd><dt>网络代理</dt><dd>通过启动参数 --proxy 配置</dd></dl>
    </section>`,
    `<button class="button primary" data-action="close-modal">${icon("check")}完成</button>`, false, "settings-modal");
}

function addRootModal() {
  return modalFrame("添加收藏目录", `<form id="add-root-form"><label class="form-label" for="root-path">文件夹路径</label><input class="text-input" id="root-path" name="path" placeholder="例如 D:\\ACG 或 C:\\Users\\你\\Videos" autocomplete="off" required /><p class="form-hint">可以添加多个目录。添加后会扫描一次；扫描遇到读取错误时会取消保存，避免覆盖现有收藏数据。</p></form>`, `<button class="button" data-action="close-modal">取消</button><button class="button primary" type="submit" form="add-root-form">${icon("plus")}添加并扫描</button>`, true);
}

async function addRootAndScan(form) {
  const button = $('button[form="add-root-form"]');
  const path = new FormData(form).get("path");
  setBusy(button, true);
  try {
    state.roots = await invoke("add_root", { path: String(path).trim() });
    closeModal();
    renderShell();
    await scanLibrary($('[data-action="scan"]'));
  } catch (error) {
    toast(error, "error");
  } finally {
    setBusy(button, false);
  }
}

async function toggleEpisode(button) {
  const item = state.items.find((entry) => entry.path === state.selectedPath);
  if (!item) return;
  const episode = Number(button.dataset.episode);
  const total = Number(button.dataset.total);
  const watched = new Set(item.watchedEpisodes);
  if (watched.has(episode)) watched.delete(episode);
  else watched.add(episode);
  button.disabled = true;
  try {
    const updated = await invoke("set_watched", { path: item.path, watchedEpisodes: [...watched].sort((a, b) => a - b), total });
    updateItem(updated);
    render();
  } catch (error) {
    toast(error, "error");
    button.disabled = false;
  }
}

async function handleAction(action, element) {
  const module = window.MoeKooModules?.forAction?.(action);
  if (module) {
    await module.handleAction(action, element);
    return;
  }
  switch (action) {
    case "scan": await scanLibrary(element); break;
    case "reload": location.reload(); break;
    case "add-root": openModal("add-root"); break;
    case "settings": openModal("settings"); break;
    case "open-account-center": openAccountCenter(element.dataset.provider || ""); break;
    case "close-account-center": closeAccountCenter(); break;
    case "refresh-auth": await loadAuthCenter(); break;
    case "close-modal": closeModal(); break;
    case "set-theme": {
      const theme = element.dataset.theme;
      if (theme !== "light" && theme !== "dark") break;
      state.theme = theme;
      localStorage.setItem("moe-koo-rs-theme", theme);
      applyTheme();
      renderModal();
      break;
    }
    case "filter": state.filter = element.dataset.kind; state.selectedPath = null; render(); break;
    case "clear-filter": state.filter = "all"; state.query = ""; render(); break;
    case "select-item": state.selectedPath = element.dataset.path; render(); break;
    case "open-path":
      try { await invoke("open_path", { path: element.dataset.path }); } catch (error) { toast(error, "error"); }
      break;
    case "rating": {
      const item = state.items.find((entry) => entry.path === state.selectedPath);
      if (!item) break;
      const rating = Number(element.dataset.value);
      try {
        await invoke("set_rating", { path: item.path, rating });
        item.rating = rating;
        render();
        toast(`评分已保存：${rating} 分`);
      } catch (error) { toast(error, "error"); }
      break;
    }
    case "toggle-episode": await toggleEpisode(element); break;
    case "match-local": {
      const path = element.dataset.path;
      setBusy(element, true);
      try {
        updateItem(await invoke("match_local", { path }));
        render();
        toast("Bangumi 条目匹配成功");
      } catch (error) { toast(error, "error"); } finally { setBusy(element, false); }
      break;
    }
    case "unbind-local": {
      const path = element.dataset.path;
      try {
        updateItem(await invoke("unbind_local", { path }));
        render();
        toast("已解除 Bangumi 匹配，本地收藏与进度保持不变");
      } catch (error) { toast(error, "error"); }
      break;
    }
    case "remove-root": {
      try {
        state.roots = await invoke("remove_root", { path: element.dataset.path });
        renderShell();
        renderModal();
        toast("已移除扫描目录；已有收藏记录仍保留，直到你手动清理数据库");
      } catch (error) { toast(error, "error"); }
      break;
    }
  }
}

document.addEventListener("click", (event) => {
  const viewButton = event.target.closest("[data-view]");
  if (viewButton) {
    switchView(viewButton.dataset.view);
    return;
  }
  const actionElement = event.target.closest("[data-action]");
  if (!actionElement || actionElement.disabled) return;
  if (actionElement.classList.contains("account-panel-backdrop")) {
    if (event.target === actionElement) closeAccountCenter();
    return;
  }
  if (actionElement.dataset.action === "backdrop" && event.target !== actionElement) return;
  if (actionElement.dataset.action === "backdrop") {
    closeModal();
    return;
  }
  handleAction(actionElement.dataset.action, actionElement);
});

document.addEventListener("submit", async (event) => {
  const module = window.MoeKooModules?.forForm?.(event.target.id);
  if (module) {
    event.preventDefault();
    await module.handleSubmit(event.target);
    return;
  }
  if (event.target.id === "add-root-form") {
    event.preventDefault();
    await addRootAndScan(event.target);
  }
});

document.addEventListener("change", async (event) => {
  const module = window.MoeKooModules?.forChange?.(event.target.id);
  if (module) {
    await module.handleChange(event.target);
    return;
  }
  if (event.target.id === "library-sort") {
    state.sort = event.target.value;
    render();
  }
  if (event.target.id === "item-status") {
    const item = state.items.find((entry) => entry.path === event.target.dataset.itemPath);
    if (!item) return;
    try {
      await invoke("set_tracking", { path: item.path, status: event.target.value, progress: item.progress, watchedEpisodes: item.watchedEpisodes });
      item.status = event.target.value;
      item.statusLabel = state.statuses.find((status) => status.value === item.status)?.label || item.status;
      render();
      toast("收藏状态已保存");
    } catch (error) { toast(error, "error"); render(); }
  }
});

document.addEventListener("input", (event) => {
  if (event.target.id !== "library-search") return;
  state.query = event.target.value;
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    const position = event.target.selectionStart;
    render();
    const input = $("#library-search");
    if (input) {
      input.focus();
      input.setSelectionRange(position, position);
    }
  }, 160);
});

document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && state.accountOpen) {
    closeAccountCenter();
    return;
  }
  if (event.key === "Escape" && state.modal) {
    closeModal();
    return;
  }
  const typing = ["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName);
  if (!typing && !state.modal && !state.accountOpen) {
    if (event.key === "1") switchView("library");
    else {
      const item = window.MoeKooModules?.navItems?.().find((entry) => entry.shortcut === event.key);
      if (item) switchView(item.view);
    }
  }
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
    event.preventDefault();
    switchView("library").then(() => $("#library-search")?.focus());
  }
  if ((event.key === "Enter" || event.key === " ") && event.target.classList.contains("media-card")) {
    event.preventDefault();
    event.target.click();
  }
});

async function boot() {
  try {
    const info = await invoke("app_info");
    state.info = info;
    $("#view-root").innerHTML = `<div class="loading-state"><div class="loading-spinner"></div><span>正在读取本地收藏…</span></div>`;
    renderShell();
    const data = await invoke("bootstrap");
    state.items = data.items;
    state.roots = data.info.roots;
    state.lastScan = data.lastScan;
    state.kinds = data.kinds;
    state.statuses = data.statuses;
    state.info = data.info;
    state.selectedPath = state.items[0]?.path || null;
    renderShell();
    render(false);
    if (state.info.status) toast(state.info.status);
    void loadAuthCenter();
  } catch (error) {
    $("#view-root").innerHTML = `<section class="empty-state"><div class="empty-illustration">${icon("close")}</div><h2>桌面端启动失败</h2><p>${escapeHtml(error)}</p><button class="button primary" data-action="reload">重试</button></section>`;
    hydrateIcons($("#view-root"));
  }
}

window.MoeKooDesktop = { boot, state, switchView };
window.MoeKooModules?.createAll?.({
  state,
  navigate: switchView,
  invoke,
  toast,
  openModal,
  closeModal,
  setBusy,
  openAccountCenter,
  renderShell,
  renderModal,
  renderAccountPanel,
  updateAuthStatus,
  authStatus: (provider) => state.auth.providers[provider] || null,
});
boot();
