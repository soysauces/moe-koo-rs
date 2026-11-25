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
  onlineKeyword: "",
  onlineType: 2,
  onlineItems: [],
  onlineTotal: 0,
  onlineOffset: 0,
  onlineLimit: 30,
  onlineLoading: false,
  onlineLoaded: false,
  onlineRequest: 0,
  onlineError: null,
  onlineRecentItems: [],
  onlineRecentLoading: false,
  onlineRecentLoaded: false,
  onlineRecentRequest: 0,
  onlineRecentType: null,
  onlineRecentError: null,
  calendarDays: [],
  calendarSelectedDay: null,
  calendarLoading: false,
  calendarLoaded: false,
  calendarRequest: 0,
  authStatus: null,
  authLoading: false,
  authError: null,
  authRequest: 0,
  loginQrCode: null,
  loginQrLoading: false,
  loginQrError: null,
  showLoginQr: false,
  loginQrRequest: 0,
  modal: null,
  theme: localStorage.getItem("bangumi-rs-theme") || "light",
};

const coverCache = new Map();
let coverObserver = null;
let searchTimer = null;

const onlineCategories = [
  { type: 1, key: "book", label: "书籍", english: "BOOKS", icon: "book", description: "从小说到漫画，在文字与分镜之间发现下一本想读的作品。" },
  { type: 2, key: "anime", label: "动画", english: "ANIME", icon: "play", description: "热门动画、季度新作与当周放送，一站式找到下一部想看的作品。" },
  { type: 3, key: "music", label: "音乐", english: "MUSIC", icon: "music", description: "动画歌曲、游戏原声与独立专辑，按 Bangumi 排行探索好音乐。" },
  { type: 4, key: "game", label: "游戏", english: "GAMES", icon: "game", description: "从视觉小说到主机游戏，浏览热门作品与最近更新的条目。" },
  { type: 6, key: "real", label: "三次元", english: "LIVE ACTION", icon: "film", description: "电影、电视剧与综艺，用 Bangumi 公开数据发现真实世界的作品。" },
];

function onlineCategory(type) {
  return onlineCategories.find((category) => category.type === type) || onlineCategories[1];
}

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

function authTime(timestamp) {
  if (!timestamp) return "";
  return new Date(timestamp * 1000).toLocaleTimeString("zh-CN", {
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
  const label = $("#theme-label");
  if (label) label.textContent = state.theme === "dark" ? "浅色模式" : "深色模式";
  const button = $('[data-action="theme"]');
  if (button) button.innerHTML = `${icon(state.theme === "dark" ? "sun" : "moon")}<span id="theme-label">${state.theme === "dark" ? "浅色模式" : "深色模式"}</span>`;
  hydrateIcons(button);
}

function renderAccountIndicator() {
  const button = $("#account-indicator");
  if (!button) return;
  const user = state.authStatus?.user;
  if (user) {
    const name = user.nickname || user.username || "Bangumi 用户";
    button.className = `account-indicator connected ${state.authLoading ? "checking" : ""}`;
    button.setAttribute("aria-label", `Bangumi 已登录：${name}，打开账号设置`);
    button.innerHTML = `<span class="account-indicator-avatar">${icon("user")}${user.avatar ? `<img alt="" data-cover-url="${escapeHtml(user.avatar)}" />` : ""}</span><span class="account-indicator-copy"><strong>${escapeHtml(name)}</strong><span>${state.authLoading ? "正在验证" : "已连接 Bangumi"}</span></span>${icon("chevron-right")}`;
  } else {
    const error = state.authStatus?.error || state.authError || state.info?.authError;
    button.className = `account-indicator ${error ? "invalid" : ""} ${state.authLoading ? "checking" : ""}`;
    button.setAttribute("aria-label", error ? "Bangumi 登录已失效，打开账号设置" : "Bangumi 未登录，打开账号设置");
    button.innerHTML = `<span class="account-indicator-avatar">${icon(state.authLoading ? "clock" : "user")}</span><span class="account-indicator-copy"><strong>${state.authLoading ? "检查登录状态" : error ? "登录已失效" : "未登录 Bangumi"}</strong><span>${error ? "点击重新登录" : "点击连接账号"}</span></span>${icon("chevron-right")}`;
  }
  hydrateIcons(button);
  observeCovers(button);
}

function renderShell() {
  if (state.info) {
    $("#app-version").textContent = `v${state.info.version}`;
  }
  $$(".nav-item").forEach((button) => button.classList.toggle("active", button.dataset.view === state.view));
  const roots = $("#sidebar-roots");
  roots.innerHTML = state.roots.length
    ? state.roots.map((root) => `<div class="root-mini" title="${escapeHtml(root)}">${icon("folder")}<span>${escapeHtml(pathBasename(root))}</span></div>`).join("")
    : `<div class="root-mini empty">${icon("folder")}<span>还没有收藏目录</span></div>`;
  hydrateIcons(roots);
  applyTheme();
  renderAccountIndicator();
}

const viewConfig = {
  library: ["YOUR COLLECTION", "我的收藏"],
  online: ["DISCOVER ON BANGUMI", "在线浏览"],
  calendar: ["WEEKLY SCHEDULE", "放送日历"],
};

function render(preserveScroll = true) {
  const root = $("#view-root");
  const scrollTop = preserveScroll ? root.scrollTop : 0;
  let [eyebrow, title] = viewConfig[state.view];
  if (state.view === "online") {
    const category = onlineCategory(state.onlineType);
    [eyebrow, title] = state.onlineKeyword
      ? ["SEARCH ON BANGUMI", "在线搜索"]
      : [category.english, `${category.label}首页`];
  }
  $("#view-eyebrow").textContent = eyebrow;
  $("#view-title").textContent = title;
  renderActions();
  if (state.view === "library") root.innerHTML = libraryHtml();
  if (state.view === "online") root.innerHTML = onlineHtml();
  if (state.view === "calendar") root.innerHTML = calendarHtml();
  hydrateIcons(root);
  observeCovers(root);
  root.scrollTop = scrollTop;
}

function renderActions() {
  const actions = $("#view-actions");
  if (state.view === "library") {
    actions.innerHTML = `
      <button class="button" data-action="add-root">${icon("folder-plus")}<span>添加目录</span></button>
      <button class="button primary" data-action="scan" ${state.scanning ? "disabled" : ""}>${icon(state.scanning ? "refresh" : "refresh")}<span>${state.scanning ? "正在扫描" : "扫描收藏"}</span></button>`;
  } else if (state.view === "online") {
    actions.innerHTML = `<button class="button" data-action="reload-online">${icon("refresh")}<span>${state.onlineKeyword ? "刷新结果" : "刷新首页"}</span></button>`;
  } else {
    actions.innerHTML = `<button class="button primary" data-action="reload-calendar" ${state.calendarLoading ? "disabled" : ""}>${icon("refresh")}<span>${state.calendarLoading ? "正在更新" : "刷新日历"}</span></button>`;
  }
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
      <p>添加收藏目录后，Bangumi RS 会自动识别动画、书籍、音乐、游戏和表情包。你可以随时匹配 Bangumi 条目并记录进度。</p>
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

function onlineHtml() {
  const categories = onlineCategories
    .map((category) => `<button class="category-button category-${category.key} ${state.onlineType === category.type ? "active" : ""}" data-action="online-category" data-type="${category.type}"><span data-icon="${category.icon}"></span><span>${category.label}<small>${category.english}</small></span></button>`)
    .join("");
  const binding = state.bindingPath ? bindingBanner() : "";
  const hero = onlineHero(categories);
  if (state.onlineKeyword) return `${hero}${binding}${onlineSearchHtml()}`;
  if (state.onlineLoading && !state.onlineLoaded && !state.onlineRecentLoaded) {
    return `${hero}${binding}<section class="category-showcase category-${onlineCategory(state.onlineType).key} loading-showcase"><div><div class="skeleton-line"></div><div class="skeleton-line"></div><div class="skeleton-line short"></div></div><div class="skeleton-poster"></div></section><div class="section-heading"><div><h2>正在准备分类首页</h2><p>正在读取热门排行与最近更新</p></div></div>${skeletonGrid(10)}`;
  }
  if (!state.onlineItems.length && !state.onlineRecentItems.length && (state.onlineError || state.onlineRecentError)) {
    return `${hero}${binding}${onlineErrorBanner(state.onlineError || state.onlineRecentError, "reload-online")}<section class="empty-state"><div class="empty-illustration">${icon("compass")}</div><h2>暂时无法打开${onlineCategory(state.onlineType).label}首页</h2><p>请检查网络或代理配置后重试。已经缓存过的数据仍可离线使用。</p><button class="button primary" data-action="reload-online">${icon("refresh")}重新加载</button></section>`;
  }
  return `${hero}${binding}${categoryHomeHtml(onlineCategory(state.onlineType))}`;
}

function onlineSearchHtml() {
  const cards = state.onlineItems.length
    ? `<section class="collection-grid">${state.onlineItems.map(onlineCard).join("")}</section>`
    : `<section class="empty-state"><div class="empty-illustration">${icon("search")}</div><h2>没有找到相关条目</h2><p>换一个关键词，或点击上方分类返回对应首页。</p></section>`;
  const canPrev = state.onlineOffset > 0;
  const canNext = state.onlineOffset + state.onlineLimit < state.onlineTotal;
  return `${state.onlineError ? onlineErrorBanner(state.onlineError, "reload-online") : ""}
    <div class="section-heading"><div><h2>“${escapeHtml(state.onlineKeyword)}”的搜索结果</h2><p>共 ${number(state.onlineTotal)} 项 · 使用 Bangumi API，本地缓存减少重复请求</p></div>${onlinePagination(canPrev, canNext)}</div>${cards}`;
}

function categoryHomeHtml(category) {
  const featured = state.onlineItems[0] || state.onlineRecentItems[0];
  const ranking = state.onlineItems.slice(0, 10);
  const recent = state.onlineRecentType === category.type ? state.onlineRecentItems.slice(0, 10) : [];
  const recentLoading = state.onlineRecentLoading && state.onlineRecentType === category.type;
  const canPrev = state.onlineOffset > 0;
  const canNext = state.onlineOffset + state.onlineLimit < state.onlineTotal;
  const rankingContent = ranking.length
    ? `<div class="ranking-strip">${ranking.map((meta, index) => rankCard(meta, index)).join("")}</div>`
    : state.onlineLoading
      ? skeletonGrid(6)
      : `<div class="inline-empty">热门排行暂时不可用，可以稍后刷新。</div>`;
  const recentContent = recent.length
    ? `<section class="collection-grid">${recent.map(onlineCard).join("")}</section>`
    : recentLoading
      ? skeletonGrid(6)
      : `<div class="inline-empty">${state.onlineRecentError ? "最近更新加载失败，请稍后重试。" : "暂无最近更新。"}</div>`;
  return `${categoryShowcase(category, featured)}
    ${state.onlineError ? onlineErrorBanner(state.onlineError, "reload-online") : ""}
    <section class="home-section">
      <div class="section-heading"><div><h2>${category.label}热门排行</h2><p>Bangumi 综合排名 · 共 ${number(state.onlineTotal)} 项</p></div><span class="section-note">TOP ${ranking.length || "—"}</span></div>
      ${rankingContent}
    </section>
    <section class="home-section">
      <div class="section-heading"><div><h2>最近更新</h2><p>按公开条目日期排序，发现新作与新版本</p></div>${state.onlineRecentError ? `<button class="button small" data-action="reload-online">${icon("refresh")}重试</button>` : ""}</div>
      ${recentContent}
    </section>
    ${state.onlineItems.length ? `<section class="home-section">
      <div class="section-heading"><div><h2>浏览全部${category.label}</h2><p>第 ${Math.floor(state.onlineOffset / state.onlineLimit) + 1} 页 · 使用本地缓存减少重复请求</p></div>${onlinePagination(canPrev, canNext)}</div>
      <section class="collection-grid">${state.onlineItems.map(onlineCard).join("")}</section>
    </section>` : ""}`;
}

function categoryShowcase(category, featured) {
  const recentCount = state.onlineRecentType === category.type ? Math.min(state.onlineRecentItems.length, 10) : 0;
  const featureName = featured ? metaName(featured) : "暂无精选";
  const featureMeta = featured ? `${subjectTypeLabel(featured.subjectType)}${featured.score ? ` · ★ ${featured.score.toFixed(1)}` : ""}` : "加载后显示";
  const featureContent = `<div class="category-feature-art"><div class="category-feature-fallback">${icon(category.icon)}</div>${featured?.image ? `<img class="category-feature-cover" alt="" loading="lazy" data-cover-url="${escapeHtml(featured.image)}" />` : ""}<div class="category-feature-shade"></div><span class="category-feature-badge">${icon("star")}分类精选</span><div class="category-feature-caption"><strong>${escapeHtml(featureName)}</strong><span>${escapeHtml(featureMeta)}</span></div></div>`;
  const feature = featured ? `<article class="category-feature" tabindex="0" role="button" data-action="open-subject" data-id="${featured.bgmId}" aria-label="查看 ${escapeHtml(featureName)}">${featureContent}</article>` : `<div class="category-feature feature-placeholder">${featureContent}</div>`;
  const calendarAction = category.type === 2 ? `<button class="button" data-action="view-calendar">${icon("calendar")}放送日历</button>` : "";
  return `<section class="category-showcase category-${category.key}">
    <div class="category-showcase-copy"><span class="category-kicker">${category.english} HOME</span><h2>${category.label}首页</h2><p>${category.description}</p><div class="category-stats"><span><strong>${number(state.onlineTotal)}</strong>公开条目</span><span><strong>${number(recentCount)}</strong>最近更新</span></div><div class="category-home-actions">${featured ? `<button class="button primary" data-action="open-subject" data-id="${featured.bgmId}">${icon("play")}查看精选</button>` : ""}${calendarAction}</div></div>
    ${feature}
  </section>`;
}

function rankCard(meta, index) {
  return `<article class="rank-card" tabindex="0" role="button" data-action="open-subject" data-id="${meta.bgmId}" aria-label="查看 ${escapeHtml(metaName(meta))}"><span class="rank-number">${String(index + 1).padStart(2, "0")}</span>${posterImage(meta, metaName(meta))}<span class="rank-card-copy"><strong>${escapeHtml(metaName(meta))}</strong><span>${meta.score ? `★ ${meta.score.toFixed(1)}` : "暂无评分"} · ${escapeHtml(meta.date || "日期未知")}</span></span></article>`;
}

function onlinePagination(canPrev, canNext) {
  return `<div class="pagination"><button class="icon-button" data-action="online-prev" ${canPrev ? "" : "disabled"} aria-label="上一页">${icon("chevron-left")}</button><span>${Math.floor(state.onlineOffset / state.onlineLimit) + 1} / ${Math.max(1, Math.ceil(state.onlineTotal / state.onlineLimit))}</span><button class="icon-button" data-action="online-next" ${canNext ? "" : "disabled"} aria-label="下一页">${icon("chevron-right")}</button></div>`;
}

function onlineErrorBanner(error, action) {
  return `<div class="online-error">${icon("close")}<span>${escapeHtml(error)}</span><button class="button small" data-action="${action}">重试</button></div>`;
}

function onlineHero(categories = "") {
  const category = onlineCategory(state.onlineType);
  return `<section class="online-hero"><h2>发现下一部喜欢的作品</h2><p>进入${category.label}首页浏览热门与最新条目，或直接搜索标题、匹配本地收藏。</p><form class="online-search-row" id="online-search-form"><label class="search-field">${icon("search")}<input name="keyword" type="search" placeholder="搜索${category.label}、标题或译名…" value="${escapeHtml(state.onlineKeyword)}" /></label><button class="button primary" type="submit">${icon("search")}搜索</button></form><div class="online-categories">${categories}</div></section>`;
}

function onlineCard(meta) {
  const bind = state.bindingPath ? `<button class="card-bind-button" data-action="bind-subject" data-id="${meta.bgmId}">绑定到此收藏</button>` : "";
  return `<article class="media-card" tabindex="0" role="button" data-action="open-subject" data-id="${meta.bgmId}" aria-label="查看 ${escapeHtml(metaName(meta))}">
    ${posterImage(meta, metaName(meta), `${bind}<span class="poster-badge">${escapeHtml(subjectTypeLabel(meta.subjectType))}</span>`)}
    <div class="media-info"><div class="media-title" title="${escapeHtml(metaName(meta))}">${escapeHtml(metaName(meta))}</div><div class="media-subtitle">${meta.score ? `<span class="score">${icon("star")}${meta.score.toFixed(1)}</span><span class="dot"></span>` : ""}<span>${escapeHtml(meta.date || "日期未知")}</span></div></div>
  </article>`;
}

function subjectTypeLabel(type) {
  return ({ 1: "书籍", 2: "动画", 3: "音乐", 4: "游戏", 6: "三次元" })[type] || "条目";
}

function bindingBanner() {
  const item = state.items.find((entry) => entry.path === state.bindingPath);
  return `<div class="binding-banner">${icon("link")}<span>正在为 <strong>${escapeHtml(item?.title || "本地收藏")}</strong> 选择 Bangumi 条目，点击封面上的“绑定到此收藏”。</span><button class="button small" data-action="cancel-binding">取消</button></div>`;
}

function skeletonGrid(count) {
  return `<div class="skeleton-grid">${Array.from({ length: count }, () => `<div class="skeleton-card"><div class="skeleton-poster"></div><div class="skeleton-line"></div><div class="skeleton-line short"></div></div>`).join("")}</div>`;
}

function calendarHtml() {
  if (state.calendarLoading && !state.calendarLoaded) {
    const tabs = Array.from({ length: 7 }, () => '<div class="calendar-day-tab calendar-tab-skeleton"><div class="skeleton-line"></div><div class="skeleton-line short"></div></div>').join("");
    return `<div class="calendar-note">${icon("clock")}正在读取 UTC+8 当周放送表…</div><div class="calendar-day-tabs" aria-hidden="true">${tabs}</div>${skeletonGrid(10)}`;
  }
  const today = new Date().getDay() || 7;
  const selectedDay = state.calendarDays.find((day) => Number(day.weekday.id) === Number(state.calendarSelectedDay)) || state.calendarDays.find((day) => Number(day.weekday.id) === today) || state.calendarDays[0];
  if (!selectedDay) return `<div class="inline-empty">本周暂无放送数据</div>`;
  const tabs = state.calendarDays.map((day) => {
    const weekday = Number(day.weekday.id);
    const isToday = weekday === today;
    const isSelected = weekday === Number(selectedDay.weekday.id);
    const dayName = day.weekday.cn || `星期${weekday}`;
    return `<button class="calendar-day-tab ${isToday ? "today" : ""} ${isSelected ? "active" : ""}" type="button" data-action="select-calendar-day" data-weekday="${weekday}" aria-pressed="${isSelected}" aria-label="${escapeHtml(dayName)}，${day.items.length} 部放送${isToday ? "，今天" : ""}"><span>${escapeHtml(dayName)}</span><span class="calendar-tab-count"><strong>${day.items.length}</strong> 部</span>${isToday ? '<span class="calendar-tab-badge">今天</span>' : ""}</button>`;
  }).join("");
  const items = selectedDay.items.length ? selectedDay.items.map((meta) => `<button class="calendar-show-card" type="button" data-action="open-subject" data-id="${meta.bgmId}" title="${escapeHtml(metaName(meta))}"><span class="calendar-show-poster"><img alt="" loading="lazy" data-cover-url="${escapeHtml(meta.image)}" />${meta.score ? `<span class="calendar-show-score">★ ${meta.score.toFixed(1)}</span>` : ""}</span><span class="calendar-show-copy"><strong>${escapeHtml(metaName(meta))}</strong><span>${escapeHtml(subjectTypeLabel(meta.subjectType))}</span></span></button>`).join("") : `<div class="calendar-panel-empty">${icon("calendar")}<strong>当天暂无放送</strong><span>可以切换其他星期查看。</span></div>`;
  return `<div class="calendar-note">${icon("calendar")}按北京时间（UTC+8）显示一周放送，数据来自 Bangumi 公开日历。</div><nav class="calendar-day-tabs" aria-label="选择放送日期">${tabs}</nav><section class="calendar-day-panel" aria-live="polite"><div class="calendar-panel-heading"><div><p class="calendar-panel-kicker">DAILY SCHEDULE</p><h2>${escapeHtml(selectedDay.weekday.cn || `星期${selectedDay.weekday.id}`)}<span>· ${selectedDay.items.length} 部放送</span></h2></div><span class="calendar-panel-date">UTC+8</span></div><div class="calendar-show-grid">${items}</div></section>`;
}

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
  if (!viewConfig[view]) return;
  state.view = view;
  renderShell();
  render(false);
  if (view === "online" && !state.onlineLoaded && !state.onlineLoading) loadOnlineHome(state.onlineType || 2);
  if (view === "calendar" && !state.calendarLoaded && !state.calendarLoading) loadCalendar();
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

async function loadOnlineHome(type = state.onlineType || 2) {
  state.onlineKeyword = "";
  state.onlineType = type;
  state.onlineOffset = 0;
  state.onlineItems = [];
  state.onlineTotal = 0;
  state.onlineLoaded = false;
  state.onlineError = null;
  state.onlineRecentItems = [];
  state.onlineRecentLoaded = false;
  state.onlineRecentType = type;
  state.onlineRecentError = null;
  await Promise.all([loadOnline("", type, 0), loadOnlineRecent(type)]);
}

async function loadOnline(keyword = state.onlineKeyword, type = state.onlineType, offset = 0) {
  const request = ++state.onlineRequest;
  state.onlineKeyword = keyword;
  state.onlineType = type;
  state.onlineOffset = offset;
  state.onlineLoading = true;
  state.onlineError = null;
  render(false);
  try {
    const page = await invoke("online_search", { keyword, subjectType: type, offset, sort: "rank" });
    if (request !== state.onlineRequest) return;
    state.onlineItems = page.items;
    state.onlineTotal = page.total;
    state.onlineLimit = page.limit || 30;
    state.onlineOffset = page.offset;
    state.onlineLoaded = true;
  } catch (error) {
    if (request !== state.onlineRequest) return;
    state.onlineError = String(error);
    toast(error, "error");
  } finally {
    if (request === state.onlineRequest) {
      state.onlineLoading = false;
      render(false);
    }
  }
}

async function loadOnlineRecent(type) {
  const request = ++state.onlineRecentRequest;
  state.onlineRecentType = type;
  state.onlineRecentLoading = true;
  state.onlineRecentError = null;
  render(false);
  try {
    const page = await invoke("online_search", { keyword: "", subjectType: type, offset: 0, sort: "date" });
    if (request !== state.onlineRecentRequest) return;
    state.onlineRecentItems = page.items;
    state.onlineRecentLoaded = true;
  } catch (error) {
    if (request !== state.onlineRecentRequest) return;
    state.onlineRecentItems = [];
    state.onlineRecentError = String(error);
  } finally {
    if (request === state.onlineRecentRequest) {
      state.onlineRecentLoading = false;
      render(false);
    }
  }
}

async function loadCalendar() {
  const request = ++state.calendarRequest;
  state.calendarLoading = true;
  render(false);
  try {
    const days = await invoke("calendar");
    if (request !== state.calendarRequest) return;
    state.calendarDays = days;
    const today = new Date().getDay() || 7;
    const hasSelectedDay = days.some((day) => Number(day.weekday.id) === Number(state.calendarSelectedDay));
    state.calendarSelectedDay = hasSelectedDay ? Number(state.calendarSelectedDay) : Number(days.find((day) => Number(day.weekday.id) === today)?.weekday.id || days[0]?.weekday.id) || null;
    state.calendarLoaded = true;
  } catch (error) {
    if (request !== state.calendarRequest) return;
    toast(error, "error");
  } finally {
    if (request === state.calendarRequest) {
      state.calendarLoading = false;
      render(false);
    }
  }
}

function openModal(type, extra = {}) {
  state.modal = { type, ...extra };
  renderModal();
}

function closeModal() {
  state.modal = null;
  $("#modal-root").innerHTML = "";
}

function renderModal() {
  const root = $("#modal-root");
  if (!state.modal) {
    root.innerHTML = "";
    return;
  }
  if (state.modal.type === "settings") root.innerHTML = settingsModal();
  if (state.modal.type === "add-root") root.innerHTML = addRootModal();
  if (state.modal.type === "subject") root.innerHTML = subjectModal();
  hydrateIcons(root);
  observeCovers(root);
}

function modalFrame(title, body, footer = "", small = false) {
  return `<div class="modal-backdrop" data-action="backdrop"><section class="modal ${small ? "small" : ""}" role="dialog" aria-modal="true" aria-label="${escapeHtml(title)}"><header class="modal-header"><h2>${escapeHtml(title)}</h2><button class="icon-button" data-action="close-modal" aria-label="关闭">${icon("close")}</button></header><div class="modal-body">${body}</div>${footer ? `<footer class="modal-footer">${footer}</footer>` : ""}</section></div>`;
}

function accountSettingsHtml() {
  const checkedLabel = state.authStatus?.checkedAt ? `最近验证 ${authTime(state.authStatus.checkedAt)}` : "";
  if (state.authLoading) {
    return `<section class="account-section"><div class="detail-section-title"><span>Bangumi 账号</span><span class="auth-connected checking">检查中</span></div><div class="auth-notice">${icon("clock")}正在检查已保存的登录令牌…</div></section>`;
  }
  if (state.authStatus?.user) {
    const user = state.authStatus.user;
    return `<section class="account-section"><div class="detail-section-title"><span>Bangumi 账号</span><span class="auth-connected">已连接</span></div><div class="account-card"><div class="account-avatar">${user.avatar ? `<img alt="" data-cover-url="${escapeHtml(user.avatar)}" />` : icon("user")}</div><div class="account-copy"><strong>${escapeHtml(user.nickname || user.username)}</strong><span>@${escapeHtml(user.username)} · ID ${user.id}</span></div><button class="button small" data-action="logout">退出登录</button></div><p class="form-hint auth-check-detail">${icon("check")}${checkedLabel || "令牌已通过验证"} · 已保存到系统凭据管理器。退出登录只会删除本机保存的令牌，不会更改 Bangumi 账号。</p></section>`;
  }
  const error = state.authStatus?.error || state.authError || state.info?.authError;
  const qrPanel = state.showLoginQr ? `<div class="login-qr-panel"><div class="login-qr-frame">${state.loginQrLoading ? `<div class="loading-spinner"></div>` : state.loginQrCode ? `<img src="${escapeHtml(state.loginQrCode)}" alt="Bangumi 官方登录页二维码" />` : `<span>${escapeHtml(state.loginQrError || "二维码加载失败")}</span>`}</div><div class="login-qr-copy"><strong>用 iPhone 相机扫码</strong><span>扫码后在 Safari 中登录并生成令牌。二维码只打开官方页面，不会自动同步网页登录状态。</span>${state.loginQrError ? `<button class="button small" data-action="load-login-qr">${icon("refresh")}重试</button>` : `<button class="button small" data-action="open-login-page">${icon("external")}在电脑浏览器打开</button>`}</div></div>` : "";
  return `<section class="account-section"><div class="detail-section-title"><span>Bangumi 账号</span><span class="auth-connected ${error ? "invalid" : ""}">${error ? "需要重新登录" : "未连接"}</span>${state.authStatus?.tokenStored ? `<button class="button small" data-action="refresh-auth">${icon("refresh")}重试</button>` : ""}</div>
    ${error ? `<div class="auth-notice error">${icon("close")}<div class="auth-notice-copy"><span>${escapeHtml(error)}</span>${checkedLabel ? `<small>${checkedLabel}</small>` : ""}</div></div>` : ""}
    <div class="auth-login-actions"><button class="button primary" data-action="open-login-page">${icon("user")}使用账号密码登录</button><button class="button" data-action="toggle-login-qr">${icon("qr")}${state.showLoginQr ? "收起二维码" : "iPhone 扫码"}</button><button class="button" data-action="open-token-page">${icon("key")}打开令牌页面</button></div>
    ${qrPanel}
    <p class="form-hint auth-login-hint">账号、密码和验证码只在 Bangumi 官方页面填写。网页登录成功后，仍需生成个人访问令牌并粘贴回客户端，客户端才会显示已登录。</p>
    <form id="access-token-form" class="token-form"><label class="form-label" for="access-token">个人访问令牌</label><div class="token-input-row"><input class="text-input" id="access-token" name="token" type="password" placeholder="粘贴 Bangumi 个人访问令牌" autocomplete="off" spellcheck="false" required /><button class="button primary" type="submit">验证并登录</button></div><p class="form-hint">令牌通过 <code>/v0/me</code> 验证后保存到系统凭据管理器，不会写入数据库、日志或前端状态。</p></form>
    ${state.authStatus?.tokenStored ? `<button class="button small danger" data-action="logout">删除已保存令牌</button>` : ""}
  </section>`;
}

async function loadAuthStatus() {
  const request = ++state.authRequest;
  state.authLoading = true;
  state.authError = null;
  renderShell();
  renderModal();
  try {
    const status = await invoke("auth_status");
    if (request !== state.authRequest) return;
    state.authStatus = status;
    state.info = { ...state.info, authError: null };
  } catch (error) {
    if (request !== state.authRequest) return;
    state.authError = String(error);
  } finally {
    if (request === state.authRequest) {
      state.authLoading = false;
      renderShell();
      renderModal();
    }
  }
}

async function loadLoginQr() {
  const request = ++state.loginQrRequest;
  state.loginQrLoading = true;
  state.loginQrError = null;
  renderModal();
  try {
    const dataUrl = await invoke("login_qr_code");
    if (request !== state.loginQrRequest) return;
    state.loginQrCode = dataUrl;
  } catch (error) {
    if (request !== state.loginQrRequest) return;
    state.loginQrError = String(error);
  } finally {
    if (request === state.loginQrRequest) {
      state.loginQrLoading = false;
      renderModal();
    }
  }
}

function toggleLoginQr() {
  state.showLoginQr = !state.showLoginQr;
  if (!state.showLoginQr) {
    state.loginQrRequest += 1;
    state.loginQrLoading = false;
  }
  renderModal();
  if (state.showLoginQr && !state.loginQrCode && !state.loginQrLoading) {
    void loadLoginQr();
  }
}

async function saveAccessToken(form) {
  const input = $('input[name="token"]', form);
  const button = $('button[type="submit"]', form);
  state.authError = null;
  if (state.authStatus) state.authStatus = { ...state.authStatus, error: null };
  setBusy(button, true);
  try {
    state.authStatus = await invoke("save_access_token", { token: input.value });
    state.info = { ...state.info, authError: null };
    renderShell();
    renderModal();
    toast(`已登录 Bangumi：${state.authStatus.user?.nickname || state.authStatus.user?.username || "账号"}`);
  } catch (error) {
    state.authError = String(error);
    renderShell();
    renderModal();
    toast(error, "error");
  } finally {
    input.value = "";
    setBusy(button, false);
  }
}

async function logout() {
  const button = $('[data-action="logout"]');
  setBusy(button, true);
  try {
    state.authStatus = await invoke("logout");
    state.authError = null;
    renderShell();
    renderModal();
    toast("已退出 Bangumi 登录");
  } catch (error) {
    toast(error, "error");
  } finally {
    setBusy(button, false);
  }
}

function settingsModal() {
  const roots = state.roots.map((root) => `<div class="settings-root">${icon("folder")}<div class="settings-root-copy"><strong title="${escapeHtml(root)}">${escapeHtml(root)}</strong><span>${escapeHtml(pathBasename(root))}</span></div><button class="icon-button" data-action="remove-root" data-path="${escapeHtml(root)}" aria-label="移除 ${escapeHtml(pathBasename(root))}">${icon("trash")}</button></div>`).join("");
  return modalFrame("设置与收藏目录", `
    <p class="settings-description">Bangumi RS 是本地优先的收藏管理器。扫描只读取你添加的目录；在线功能使用 Bangumi 公开 API，账号登录仅用于访问需要授权的接口。</p>
    ${accountSettingsHtml()}
    <div class="detail-section-title"><span>收藏目录</span><button class="button small" data-action="add-root">${icon("plus")}添加目录</button></div>
    <div class="settings-list">${roots || `<p class="form-hint">还没有添加收藏目录。</p>`}</div>
    <dl class="settings-info"><dt>数据库</dt><dd>${escapeHtml(state.info?.dbPath || "")}</dd><dt>上次扫描</dt><dd>${escapeHtml(scanDate(state.lastScan))}</dd><dt>版本</dt><dd>Bangumi RS ${escapeHtml(state.info?.version || "")}</dd><dt>网络代理</dt><dd>通过启动参数 --proxy 配置</dd></dl>`,
    `<button class="button" data-action="close-modal">完成</button>`);
}

function addRootModal() {
  return modalFrame("添加收藏目录", `<form id="add-root-form"><label class="form-label" for="root-path">文件夹路径</label><input class="text-input" id="root-path" name="path" placeholder="例如 D:\\ACG 或 C:\\Users\\你\\Videos" autocomplete="off" required /><p class="form-hint">可以添加多个目录。添加后会扫描一次；扫描遇到读取错误时会取消保存，避免覆盖现有收藏数据。</p></form>`, `<button class="button" data-action="close-modal">取消</button><button class="button primary" type="submit" form="add-root-form">${icon("plus")}添加并扫描</button>`, true);
}

async function openSubject(id) {
  openModal("subject", { id, loading: true, detail: null });
  try {
    const detail = await invoke("subject_detail", { id });
    if (state.modal?.type === "subject" && state.modal.id === id) {
      state.modal = { type: "subject", id, loading: false, detail };
      renderModal();
    }
  } catch (error) {
    if (state.modal?.type === "subject" && state.modal.id === id) {
      closeModal();
      toast(error, "error");
    }
  }
}

function subjectModal() {
  if (state.modal.loading) {
    return modalFrame("Bangumi 条目", `<div class="loading-state"><div class="loading-spinner"></div><span>正在读取条目与章节信息…</span></div>`, "", true);
  }
  const { meta, episodes, episodeError } = state.modal.detail;
  const facts = [meta.score ? `★ ${meta.score.toFixed(1)}` : "", meta.rank ? `排名 #${meta.rank}` : "", meta.date || "日期未知", meta.totalEpisodes ? `${meta.totalEpisodes} 集` : meta.volumes ? `${meta.volumes} 卷` : ""].filter(Boolean);
  const bind = state.bindingPath ? `<button class="button primary" data-action="bind-subject" data-id="${meta.bgmId}">${icon("link")}绑定到此收藏</button>` : "";
  const episodeList = episodes.length ? `<div class="online-episode-list">${episodes.map((episode) => `<div class="online-episode"><span class="episode-number">${Number.isInteger(episode.sort) ? episode.sort : episode.sort.toFixed(1)}</span><div class="online-episode-copy"><strong>${escapeHtml(episode.nameCn || episode.name || "未命名")}</strong><span>${escapeHtml(episode.airdate || "放送日期未知")}${episode.duration ? ` · ${escapeHtml(episode.duration)}` : ""}</span></div></div>`).join("")}</div>` : `<p class="form-hint">${escapeHtml(episodeError || "这个条目暂时没有章节信息。")}</p>`;
  return modalFrame("Bangumi 条目", `<div class="subject-modal-hero"><div class="subject-modal-cover">${meta.image ? `<img alt="${escapeHtml(metaName(meta))}" data-cover-url="${escapeHtml(meta.image)}" />` : ""}</div><div class="subject-modal-copy"><div class="detail-kicker">${subjectTypeLabel(meta.subjectType)} · ID ${meta.bgmId}</div><h2>${escapeHtml(metaName(meta))}</h2><p class="subject-original">${escapeHtml(meta.name || "")}</p><div class="subject-facts">${facts.map((fact) => `<span class="fact-chip">${escapeHtml(fact)}</span>`).join("")}</div><div class="tag-row">${(meta.tags || []).slice(0, 10).map((tag) => `<span class="tag">${escapeHtml(tag)}</span>`).join("")}</div><div class="detail-actions"><button class="button" data-action="open-subject-page" data-id="${meta.bgmId}">${icon("external")}在浏览器打开</button>${bind}</div></div></div><section class="modal-section"><h3>简介</h3><p>${escapeHtml(meta.summary || "这个条目暂时没有简介。")}</p></section><section class="modal-section"><h3>章节与剧集</h3>${episodeList}</section>`, "", false);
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

async function bindSubject(id) {
  if (!state.bindingPath) return;
  const path = state.bindingPath;
  try {
    const updated = await invoke("match_local", { path, subjectId: id });
    updateItem(updated);
    state.bindingPath = null;
    closeModal();
    state.view = "library";
    renderShell();
    render(false);
    toast(`已将「${updated.title}」匹配到 ${metaName(updated.meta)}`);
  } catch (error) {
    toast(error, "error");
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
  switch (action) {
    case "scan": await scanLibrary(element); break;
    case "reload": location.reload(); break;
    case "add-root": openModal("add-root"); break;
    case "settings": openModal("settings"); await loadAuthStatus(); break;
    case "refresh-auth": await loadAuthStatus(); break;
    case "open-login-page":
      try { await invoke("open_login_page"); } catch (error) { toast(error, "error"); }
      break;
    case "toggle-login-qr": toggleLoginQr(); break;
    case "load-login-qr": await loadLoginQr(); break;
    case "open-token-page":
      try { await invoke("open_access_token_page"); } catch (error) { toast(error, "error"); }
      break;
    case "logout": await logout(); break;
    case "close-modal": closeModal(); break;
    case "theme":
      state.theme = state.theme === "dark" ? "light" : "dark";
      localStorage.setItem("bangumi-rs-theme", state.theme);
      applyTheme();
      break;
    case "filter": state.filter = element.dataset.kind; state.selectedPath = null; render(); break;
    case "clear-filter": state.filter = "all"; state.query = ""; render(); break;
    case "select-item": state.selectedPath = element.dataset.path; render(); break;
    case "open-path":
      try { await invoke("open_path", { path: element.dataset.path }); } catch (error) { toast(error, "error"); }
      break;
    case "open-subject": await openSubject(Number(element.dataset.id)); break;
    case "open-subject-page":
      try { await invoke("open_subject", { id: Number(element.dataset.id) }); } catch (error) { toast(error, "error"); }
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
    case "bind-item": {
      const item = state.items.find((entry) => entry.path === element.dataset.path);
      if (!item) break;
      state.bindingPath = item.path;
      state.selectedPath = item.path;
      state.view = "online";
      renderShell();
      await loadOnline(item.title, null, 0);
      break;
    }
    case "cancel-binding": state.bindingPath = null; render(); break;
    case "bind-subject": await bindSubject(Number(element.dataset.id)); break;
    case "online-category": await loadOnlineHome(Number(element.dataset.type)); break;
    case "online-prev": await loadOnline(state.onlineKeyword, state.onlineType, Math.max(0, state.onlineOffset - state.onlineLimit)); break;
    case "online-next": await loadOnline(state.onlineKeyword, state.onlineType, state.onlineOffset + state.onlineLimit); break;
    case "reload-online": await (state.onlineKeyword ? loadOnline() : loadOnlineHome()); break;
    case "view-calendar": await switchView("calendar"); break;
    case "select-calendar-day": state.calendarSelectedDay = Number(element.dataset.weekday); render(false); break;
    case "reload-calendar": await loadCalendar(); break;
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
  if (actionElement.dataset.action === "backdrop" && event.target !== actionElement) return;
  if (actionElement.dataset.action === "backdrop") {
    closeModal();
    return;
  }
  handleAction(actionElement.dataset.action, actionElement);
});

document.addEventListener("submit", async (event) => {
  if (event.target.id === "online-search-form") {
    event.preventDefault();
    await loadOnline(String(new FormData(event.target).get("keyword") || "").trim(), state.onlineType, 0);
  }
  if (event.target.id === "add-root-form") {
    event.preventDefault();
    await addRootAndScan(event.target);
  }
  if (event.target.id === "access-token-form") {
    event.preventDefault();
    await saveAccessToken(event.target);
  }
  if (event.target.id === "bind-form") {
    event.preventDefault();
    const id = Number(new FormData(event.target).get("subjectId"));
    if (!Number.isSafeInteger(id) || id <= 0) {
      toast("请输入有效的 Bangumi ID", "error");
      return;
    }
    try {
      updateItem(await invoke("match_local", { path: event.target.dataset.path, subjectId: id }));
      render();
      toast("已按 Bangumi ID 绑定");
    } catch (error) { toast(error, "error"); }
  }
});

document.addEventListener("change", async (event) => {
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
  if (event.key === "Escape" && state.modal) {
    closeModal();
    return;
  }
  const typing = ["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName);
  if (!typing && !state.modal && ["1", "2", "3"].includes(event.key)) {
    switchView(({ 1: "library", 2: "online", 3: "calendar" })[event.key]);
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
    void loadAuthStatus();
  } catch (error) {
    $("#view-root").innerHTML = `<section class="empty-state"><div class="empty-illustration">${icon("close")}</div><h2>桌面端启动失败</h2><p>${escapeHtml(error)}</p><button class="button primary" data-action="reload">重试</button></section>`;
    hydrateIcons($("#view-root"));
  }
}

window.BangumiDesktop = { boot, state };
boot();
