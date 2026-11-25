(() => {
  window.MoeKooModules.register({
    id: "bangumi",
    views: ["online"],
    navItems: [
      { view: "online", label: "Bangumi 浏览", icon: "compass", shortcut: "2" },
    ],
    actions: [
      "reload-online", "online-category", "online-prev", "online-next",
      "view-calendar", "select-calendar-day", "reload-calendar",
      "bind-item", "cancel-binding", "bind-subject",
      "open-subject", "open-subject-page",
      "open-login-page", "toggle-login-qr", "load-login-qr",
      "open-token-page", "bangumi-logout",
    ],
    forms: ["online-search-form", "bind-form", "access-token-form"],
    modals: ["subject"],
    create(ctx) {
      const s = {
        auth: null,
        loginQrCode: null,
        loginQrLoading: false,
        loginQrError: null,
        showLoginQr: false,
        loginQrRequest: 0,
        online: {
          keyword: "", type: 2, items: [], total: 0, offset: 0, limit: 30,
          loading: false, loaded: false, request: 0, error: null,
          recentItems: [], recentLoading: false, recentLoaded: false,
          recentRequest: 0, recentType: null, recentError: null,
        },
        calendar: {
          days: [], selectedDay: null, loading: false, loaded: false, open: false, request: 0,
        },
      };

      function authTime(timestamp) {
        if (!timestamp) return "";
        return new Date(timestamp * 1000).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" });
      }

      async function refreshBangumiAuth() {
        s.auth = await ctx.invoke("auth_provider_status", { provider: "bangumi" });
        return s.auth;
      }

      function bangumiAccountHtml(status) {
        const auth = s.auth?.error ? s.auth : (status || s.auth || {});
        if (auth.state === "connected" && auth.user) {
          const user = auth.user;
          const checked = auth.checkedAt ? `最近验证 ${authTime(auth.checkedAt)}` : "令牌已通过验证";
          return `<div class="account-card"><div class="account-avatar">${user.avatar ? `<img alt="" data-cover-url="${escapeHtml(user.avatar)}" />` : icon("user")}</div><div class="account-copy"><strong>${escapeHtml(user.nickname || user.username)}</strong><span>@${escapeHtml(user.username)} · ID ${escapeHtml(user.id)}</span></div><button class="button small" data-action="bangumi-logout">退出登录</button></div><p class="form-hint auth-check-detail">${icon("check")}${checked} · 令牌保存在系统凭据管理器。退出不会更改 Bangumi 账号。</p>`;
        }
        const qrPanel = s.showLoginQr ? `<div class="login-qr-panel"><div class="login-qr-frame">${s.loginQrLoading ? `<div class="loading-spinner"></div>` : s.loginQrCode ? `<img src="${escapeHtml(s.loginQrCode)}" alt="Bangumi 官方登录页二维码" />` : `<span>${escapeHtml(s.loginQrError || "二维码加载失败")}</span>`}</div><div class="login-qr-copy"><strong>用 iPhone 相机扫码</strong><span>扫码后在 Safari 中登录并生成令牌。二维码只打开官方页面，不会自动同步网页登录状态。</span>${s.loginQrError ? `<button class="button small" data-action="load-login-qr">${icon("refresh")}重试</button>` : `<button class="button small" data-action="open-login-page">${icon("external")}在电脑浏览器打开</button>`}</div></div>` : "";
        return `${auth.error ? `<div class="auth-notice error">${icon("close")}<div class="auth-notice-copy"><span>${escapeHtml(auth.error)}</span>${auth.checkedAt ? `<small>最近验证 ${authTime(auth.checkedAt)}</small>` : ""}</div></div>` : ""}
          <div class="auth-login-actions"><button class="button primary" data-action="open-login-page">${icon("user")}使用账号密码登录</button><button class="button" data-action="toggle-login-qr">${icon("qr")}${s.showLoginQr ? "收起二维码" : "iPhone 扫码"}</button><button class="button" data-action="open-token-page">${icon("key")}打开令牌页面</button></div>
          ${qrPanel}
          <p class="form-hint auth-login-hint">账号、密码和验证码只在 Bangumi 官方页面填写。网页登录成功后，仍需生成个人访问令牌并粘贴回客户端。</p>
          <form id="access-token-form" class="token-form"><label class="form-label" for="access-token">个人访问令牌</label><div class="token-input-row"><input class="text-input" id="access-token" name="token" type="password" placeholder="粘贴 Bangumi 个人访问令牌" autocomplete="off" spellcheck="false" required /><button class="button primary" type="submit">验证并登录</button></div><p class="form-hint">令牌通过 <code>/v0/me</code> 验证后保存，不会写入数据库、日志或前端状态。</p></form>
          ${auth.tokenStored ? `<button class="button small danger" data-action="bangumi-logout">删除已保存令牌</button>` : ""}`;
      }

      async function loadLoginQr() {
        const request = ++s.loginQrRequest;
        s.loginQrLoading = true;
        s.loginQrError = null;
        ctx.renderAccountPanel();
        try {
          const dataUrl = await ctx.invoke("login_qr_code");
          if (request !== s.loginQrRequest) return;
          s.loginQrCode = dataUrl;
        } catch (error) {
          if (request !== s.loginQrRequest) return;
          s.loginQrError = String(error);
        } finally {
          if (request === s.loginQrRequest) {
            s.loginQrLoading = false;
            ctx.renderAccountPanel();
          }
        }
      }

      function toggleLoginQr() {
        s.showLoginQr = !s.showLoginQr;
        if (!s.showLoginQr) {
          s.loginQrRequest += 1;
          s.loginQrLoading = false;
        }
        ctx.renderAccountPanel();
        if (s.showLoginQr && !s.loginQrCode && !s.loginQrLoading) void loadLoginQr();
      }

      async function saveAccessToken(form) {
        const input = $('input[name="token"]', form);
        const button = $('button[type="submit"]', form);
        ctx.setBusy(button, true);
        try {
          s.auth = await ctx.invoke("save_access_token", { token: input.value });
          ctx.updateAuthStatus(s.auth);
          ctx.toast(`已登录 Bangumi：${s.auth.user?.nickname || s.auth.user?.username || "账号"}`);
        } catch (error) {
          s.auth = { ...(s.auth || {}), state: "error", error: String(error) };
          ctx.updateAuthStatus(s.auth);
          ctx.toast(error, "error");
        } finally {
          input.value = "";
          ctx.setBusy(button, false);
        }
      }

      async function logoutBangumi() {
        const button = $('[data-action="bangumi-logout"]');
        ctx.setBusy(button, true);
        try {
          s.auth = await ctx.invoke("auth_logout", { provider: "bangumi" });
          ctx.updateAuthStatus(s.auth);
          ctx.toast("已退出 Bangumi，ASMR 账号不受影响");
        } catch (error) {
          ctx.toast(error, "error");
        } finally {
          ctx.setBusy(button, false);
        }
      }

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

      function onlineHtml() {
        const categories = onlineCategories
          .map((category) => `<button class="category-button category-${category.key} ${s.online.type === category.type ? "active" : ""}" data-action="online-category" data-type="${category.type}"><span data-icon="${category.icon}"></span><span>${category.label}<small>${category.english}</small></span></button>`)
          .join("");
        const binding = ctx.state.bindingPath ? bindingBanner() : "";
        const hero = onlineHero(categories);
        if (s.online.keyword) return `${hero}${binding}${onlineSearchHtml()}`;
        if (s.online.loading && !s.online.loaded && !s.online.recentLoaded) {
          return `${hero}${binding}<section class="category-showcase category-${onlineCategory(s.online.type).key} loading-showcase"><div><div class="skeleton-line"></div><div class="skeleton-line"></div><div class="skeleton-line short"></div></div><div class="skeleton-poster"></div></section><div class="section-heading"><div><h2>正在准备分类首页</h2><p>正在读取热门排行与最近更新</p></div></div>${skeletonGrid(10)}`;
        }
        if (!s.online.items.length && !s.online.recentItems.length && (s.online.error || s.online.recentError)) {
          return `${hero}${binding}${onlineErrorBanner(s.online.error || s.online.recentError, "reload-online")}<section class="empty-state"><div class="empty-illustration">${icon("compass")}</div><h2>暂时无法打开${onlineCategory(s.online.type).label}首页</h2><p>请检查网络或代理配置后重试。已经缓存过的数据仍可离线使用。</p><button class="button primary" data-action="reload-online">${icon("refresh")}重新加载</button></section>`;
        }
        return `${hero}${binding}${categoryHomeHtml(onlineCategory(s.online.type))}`;
      }

      function onlineSearchHtml() {
        const cards = s.online.items.length
          ? `<section class="collection-grid">${s.online.items.map(onlineCard).join("")}</section>`
          : `<section class="empty-state"><div class="empty-illustration">${icon("search")}</div><h2>没有找到相关条目</h2><p>换一个关键词，或点击上方分类返回对应首页。</p></section>`;
        const canPrev = s.online.offset > 0;
        const canNext = s.online.offset + s.online.limit < s.online.total;
        return `${s.online.error ? onlineErrorBanner(s.online.error, "reload-online") : ""}
    <div class="section-heading"><div><h2>“${escapeHtml(s.online.keyword)}”的搜索结果</h2><p>共 ${number(s.online.total)} 项 · 使用 Bangumi API，本地缓存减少重复请求</p></div>${onlinePagination(canPrev, canNext)}</div>${cards}`;
      }

      function categoryHomeHtml(category) {
        const featured = s.online.items[0] || s.online.recentItems[0];
        const ranking = s.online.items.slice(0, 10);
        const recent = s.online.recentType === category.type ? s.online.recentItems.slice(0, 10) : [];
        const recentLoading = s.online.recentLoading && s.online.recentType === category.type;
        const canPrev = s.online.offset > 0;
        const canNext = s.online.offset + s.online.limit < s.online.total;
        const rankingContent = ranking.length
          ? `<div class="ranking-strip">${ranking.map((meta, index) => rankCard(meta, index)).join("")}</div>`
          : s.online.loading
            ? skeletonGrid(6)
            : `<div class="inline-empty">热门排行暂时不可用，可以稍后刷新。</div>`;
        const recentContent = recent.length
          ? `<section class="collection-grid">${recent.map(onlineCard).join("")}</section>`
          : recentLoading
            ? skeletonGrid(6)
            : `<div class="inline-empty">${s.online.recentError ? "最近更新加载失败，请稍后重试。" : "暂无最近更新。"}</div>`;
        const calendar = category.type === 2 && s.calendar.open ? calendarBrowseHtml() : "";
        return `${categoryShowcase(category, featured)}
    ${calendar}
    ${s.online.error ? onlineErrorBanner(s.online.error, "reload-online") : ""}
    <section class="home-section">
      <div class="section-heading"><div><h2>${category.label}热门排行</h2><p>Bangumi 综合排名 · 共 ${number(s.online.total)} 项</p></div><span class="section-note">TOP ${ranking.length || "—"}</span></div>
      ${rankingContent}
    </section>
    <section class="home-section">
      <div class="section-heading"><div><h2>最近更新</h2><p>按公开条目日期排序，发现新作与新版本</p></div>${s.online.recentError ? `<button class="button small" data-action="reload-online">${icon("refresh")}重试</button>` : ""}</div>
      ${recentContent}
    </section>
    ${s.online.items.length ? `<section class="home-section">
      <div class="section-heading"><div><h2>浏览全部${category.label}</h2><p>第 ${Math.floor(s.online.offset / s.online.limit) + 1} 页 · 使用本地缓存减少重复请求</p></div>${onlinePagination(canPrev, canNext)}</div>
      <section class="collection-grid">${s.online.items.map(onlineCard).join("")}</section>
    </section>` : ""}`;
      }

      function categoryShowcase(category, featured) {
        const recentCount = s.online.recentType === category.type ? Math.min(s.online.recentItems.length, 10) : 0;
        const featureName = featured ? metaName(featured) : "暂无精选";
        const featureMeta = featured ? `${subjectTypeLabel(featured.subjectType)}${featured.score ? ` · ★ ${featured.score.toFixed(1)}` : ""}` : "加载后显示";
        const featureContent = `<div class="category-feature-art"><div class="category-feature-fallback">${icon(category.icon)}</div>${featured?.image ? `<img class="category-feature-cover" alt="" loading="lazy" data-cover-url="${escapeHtml(featured.image)}" />` : ""}<div class="category-feature-shade"></div><span class="category-feature-badge">${icon("star")}分类精选</span><div class="category-feature-caption"><strong>${escapeHtml(featureName)}</strong><span>${escapeHtml(featureMeta)}</span></div></div>`;
        const feature = featured ? `<article class="category-feature" tabindex="0" role="button" data-action="open-subject" data-id="${featured.bgmId}" aria-label="查看 ${escapeHtml(featureName)}">${featureContent}</article>` : `<div class="category-feature feature-placeholder">${featureContent}</div>`;
        const calendarAction = category.type === 2 ? `<button class="button" data-action="view-calendar" aria-expanded="${s.calendar.open}" aria-controls="bangumi-calendar">${icon("calendar")}${s.calendar.open ? "收起日历" : "放送日历"}</button>` : "";
        return `<section class="category-showcase category-${category.key}">
    <div class="category-showcase-copy"><span class="category-kicker">${category.english} HOME</span><h2>${category.label}首页</h2><p>${category.description}</p><div class="category-stats"><span><strong>${number(s.online.total)}</strong>公开条目</span><span><strong>${number(recentCount)}</strong>最近更新</span></div><div class="category-home-actions">${featured ? `<button class="button primary" data-action="open-subject" data-id="${featured.bgmId}">${icon("play")}查看精选</button>` : ""}${calendarAction}</div></div>
    ${feature}
  </section>`;
      }

      function rankCard(meta, index) {
        return `<article class="rank-card" tabindex="0" role="button" data-action="open-subject" data-id="${meta.bgmId}" aria-label="查看 ${escapeHtml(metaName(meta))}"><span class="rank-number">${String(index + 1).padStart(2, "0")}</span>${posterImage(meta, metaName(meta))}<span class="rank-card-copy"><strong>${escapeHtml(metaName(meta))}</strong><span>${meta.score ? `★ ${meta.score.toFixed(1)}` : "暂无评分"} · ${escapeHtml(meta.date || "日期未知")}</span></span></article>`;
      }

      function onlinePagination(canPrev, canNext) {
        return `<div class="pagination"><button class="icon-button" data-action="online-prev" ${canPrev ? "" : "disabled"} aria-label="上一页">${icon("chevron-left")}</button><span>${Math.floor(s.online.offset / s.online.limit) + 1} / ${Math.max(1, Math.ceil(s.online.total / s.online.limit))}</span><button class="icon-button" data-action="online-next" ${canNext ? "" : "disabled"} aria-label="下一页">${icon("chevron-right")}</button></div>`;
      }

      function onlineHero(categories = "") {
        const category = onlineCategory(s.online.type);
        return `<section class="online-hero bangumi-hero"><div class="online-hero-copy"><span class="online-kicker">BANGUMI · DISCOVER</span><h2>发现下一部喜欢的作品</h2><p>使用 Bangumi 公开条目数据，浏览${category.label}热门与最新作品，或直接搜索标题、匹配本地收藏。</p><form class="online-search-row" id="online-search-form"><label class="search-field">${icon("search")}<input name="keyword" type="search" placeholder="搜索${category.label}、标题或译名…" value="${escapeHtml(s.online.keyword)}" /></label><button class="button primary" type="submit">${icon("search")}搜索</button></form></div><div class="bangumi-source-card"><span class="bangumi-source-icon">${icon("compass")}</span><span class="bangumi-source-copy"><strong>Bangumi 公共目录</strong><span>动画、书籍、音乐、游戏与三次元</span></span><span class="bangumi-source-status"><i></i>公开浏览</span></div></section>${categories ? `<section class="online-category-panel" aria-label="Bangumi 内容分类"><div class="online-category-label"><span>内容分类</span><small>当前 · ${category.label}</small></div><div class="online-categories">${categories}</div></section>` : ""}`;
      }

      function onlineCard(meta) {
        const bind = ctx.state.bindingPath ? `<button class="card-bind-button" data-action="bind-subject" data-id="${meta.bgmId}">绑定到此收藏</button>` : "";
        return `<article class="media-card" tabindex="0" role="button" data-action="open-subject" data-id="${meta.bgmId}" aria-label="查看 ${escapeHtml(metaName(meta))}">
    ${posterImage(meta, metaName(meta), `${bind}<span class="poster-badge">${escapeHtml(subjectTypeLabel(meta.subjectType))}</span>`)}
    <div class="media-info"><div class="media-title" title="${escapeHtml(metaName(meta))}">${escapeHtml(metaName(meta))}</div><div class="media-subtitle">${meta.score ? `<span class="score">${icon("star")}${meta.score.toFixed(1)}</span><span class="dot"></span>` : ""}<span>${escapeHtml(meta.date || "日期未知")}</span></div></div>
  </article>`;
      }

      function subjectTypeLabel(type) {
        return ({ 1: "书籍", 2: "动画", 3: "音乐", 4: "游戏", 6: "三次元" })[type] || "条目";
      }

      function bindingBanner() {
        const item = ctx.state.items.find((entry) => entry.path === ctx.state.bindingPath);
        return `<div class="binding-banner">${icon("link")}<span>正在为 <strong>${escapeHtml(item?.title || "本地收藏")}</strong> 选择 Bangumi 条目，点击封面上的“绑定到此收藏”。</span><button class="button small" data-action="cancel-binding">取消</button></div>`;
      }

      function calendarBrowseHtml() {
        if (!s.calendar.open) return "";
        const loading = s.calendar.loading && !s.calendar.loaded;
        return `<section class="bangumi-calendar-section" id="bangumi-calendar" aria-labelledby="bangumi-calendar-title">
    <div class="bangumi-calendar-heading"><div><span class="calendar-section-kicker">BANGUMI · WEEKLY SCHEDULE</span><h2 id="bangumi-calendar-title">放送日历</h2><p>在浏览动画条目时，直接查看当周每日放送。</p></div><div class="bangumi-calendar-actions"><button class="button" data-action="reload-calendar" ${loading ? "disabled" : ""}>${icon("refresh")}<span>${loading ? "正在更新" : "刷新日历"}</span></button><button class="icon-button" data-action="view-calendar" aria-label="收起放送日历">${icon("close")}</button></div></div>
    ${calendarHtml()}
  </section>`;
      }

      function calendarHtml() {
        if (s.calendar.loading && !s.calendar.loaded) {
          const tabs = Array.from({ length: 7 }, () => '<div class="calendar-day-tab calendar-tab-skeleton"><div class="skeleton-line"></div><div class="skeleton-line short"></div></div>').join("");
          return `<div class="calendar-note">${icon("clock")}正在读取 UTC+8 当周放送表…</div><div class="calendar-day-tabs" aria-hidden="true">${tabs}</div>${skeletonGrid(10)}`;
        }
        const today = new Date().getDay() || 7;
        const selectedDay = s.calendar.days.find((day) => Number(day.weekday.id) === Number(s.calendar.selectedDay)) || s.calendar.days.find((day) => Number(day.weekday.id) === today) || s.calendar.days[0];
        if (!selectedDay) return `<div class="inline-empty">本周暂无放送数据</div>`;
        const tabs = s.calendar.days.map((day) => {
          const weekday = Number(day.weekday.id);
          const isToday = weekday === today;
          const isSelected = weekday === Number(selectedDay.weekday.id);
          const dayName = day.weekday.cn || `星期${weekday}`;
          return `<button class="calendar-day-tab ${isToday ? "today" : ""} ${isSelected ? "active" : ""}" type="button" data-action="select-calendar-day" data-weekday="${weekday}" aria-pressed="${isSelected}" aria-label="${escapeHtml(dayName)}，${day.items.length} 部放送${isToday ? "，今天" : ""}"><span>${escapeHtml(dayName)}</span><span class="calendar-tab-count"><strong>${day.items.length}</strong> 部</span>${isToday ? '<span class="calendar-tab-badge">今天</span>' : ""}</button>`;
        }).join("");
        const items = selectedDay.items.length ? selectedDay.items.map((meta) => `<button class="calendar-show-card" type="button" data-action="open-subject" data-id="${meta.bgmId}" title="${escapeHtml(metaName(meta))}"><span class="calendar-show-poster"><img alt="" loading="lazy" data-cover-url="${escapeHtml(meta.image)}" />${meta.score ? `<span class="calendar-show-score">★ ${meta.score.toFixed(1)}</span>` : ""}</span><span class="calendar-show-copy"><strong>${escapeHtml(metaName(meta))}</strong><span>${escapeHtml(subjectTypeLabel(meta.subjectType))}</span></span></button>`).join("") : `<div class="calendar-panel-empty">${icon("calendar")}<strong>当天暂无放送</strong><span>可以切换其他星期查看。</span></div>`;
        return `<div class="calendar-note">${icon("calendar")}按北京时间（UTC+8）显示一周放送，数据来自 Bangumi 公开日历。</div><nav class="calendar-day-tabs" aria-label="选择放送日期">${tabs}</nav><section class="calendar-day-panel" aria-live="polite"><div class="calendar-panel-heading"><div><p class="calendar-panel-kicker">BANGUMI · DAILY SCHEDULE</p><h2>${escapeHtml(selectedDay.weekday.cn || `星期${selectedDay.weekday.id}`)}<span>· ${selectedDay.items.length} 部放送</span></h2></div><span class="calendar-panel-date">UTC+8</span></div><div class="calendar-show-grid">${items}</div></section>`;
      }

      async function loadOnlineHome(type = s.online.type || 2) {
        s.online.keyword = "";
        s.online.type = type;
        s.online.offset = 0;
        s.online.items = [];
        s.online.total = 0;
        s.online.loaded = false;
        s.online.error = null;
        s.online.recentItems = [];
        s.online.recentLoaded = false;
        s.online.recentType = type;
        s.online.recentError = null;
        await Promise.all([loadOnline("", type, 0), loadOnlineRecent(type)]);
      }

      async function loadOnline(keyword = s.online.keyword, type = s.online.type, offset = 0) {
        const request = ++s.online.request;
        s.online.keyword = keyword;
        s.online.type = type;
        s.online.offset = offset;
        s.online.loading = true;
        s.online.error = null;
        render(false);
        try {
          const page = await invoke("online_search", { keyword, subjectType: type, offset, sort: "rank" });
          if (request !== s.online.request) return;
          s.online.items = page.items;
          s.online.total = page.total;
          s.online.limit = page.limit || 30;
          s.online.offset = page.offset;
          s.online.loaded = true;
        } catch (error) {
          if (request !== s.online.request) return;
          s.online.error = String(error);
          toast(error, "error");
        } finally {
          if (request === s.online.request) {
            s.online.loading = false;
            render(false);
          }
        }
      }

      async function loadOnlineRecent(type) {
        const request = ++s.online.recentRequest;
        s.online.recentType = type;
        s.online.recentLoading = true;
        s.online.recentError = null;
        render(false);
        try {
          const page = await invoke("online_search", { keyword: "", subjectType: type, offset: 0, sort: "date" });
          if (request !== s.online.recentRequest) return;
          s.online.recentItems = page.items;
          s.online.recentLoaded = true;
        } catch (error) {
          if (request !== s.online.recentRequest) return;
          s.online.recentItems = [];
          s.online.recentError = String(error);
        } finally {
          if (request === s.online.recentRequest) {
            s.online.recentLoading = false;
            render(false);
          }
        }
      }

      async function loadCalendar() {
        const request = ++s.calendar.request;
        s.calendar.loading = true;
        render(false);
        try {
          const days = await invoke("calendar");
          if (request !== s.calendar.request) return;
          s.calendar.days = days;
          const today = new Date().getDay() || 7;
          const hasSelectedDay = days.some((day) => Number(day.weekday.id) === Number(s.calendar.selectedDay));
          s.calendar.selectedDay = hasSelectedDay ? Number(s.calendar.selectedDay) : Number(days.find((day) => Number(day.weekday.id) === today)?.weekday.id || days[0]?.weekday.id) || null;
          s.calendar.loaded = true;
        } catch (error) {
          if (request !== s.calendar.request) return;
          toast(error, "error");
        } finally {
          if (request === s.calendar.request) {
            s.calendar.loading = false;
            render(false);
          }
        }
      }

      async function openSubject(id) {
        openModal("subject", { id, loading: true, detail: null });
        try {
          const detail = await invoke("subject_detail", { id });
          if (ctx.state.modal?.type === "subject" && ctx.state.modal.id === id) {
            ctx.state.modal = { type: "subject", id, loading: false, detail };
            renderModal();
          }
        } catch (error) {
          if (ctx.state.modal?.type === "subject" && ctx.state.modal.id === id) {
            closeModal();
            toast(error, "error");
          }
        }
      }

      function subjectModal() {
        if (ctx.state.modal.loading) {
          return modalFrame("Bangumi 条目", `<div class="loading-state"><div class="loading-spinner"></div><span>正在读取条目与章节信息…</span></div>`, "", true);
        }
        const { meta, episodes, episodeError } = ctx.state.modal.detail;
        const facts = [meta.score ? `★ ${meta.score.toFixed(1)}` : "", meta.rank ? `排名 #${meta.rank}` : "", meta.date || "日期未知", meta.totalEpisodes ? `${meta.totalEpisodes} 集` : meta.volumes ? `${meta.volumes} 卷` : ""].filter(Boolean);
        const bind = ctx.state.bindingPath ? `<button class="button primary" data-action="bind-subject" data-id="${meta.bgmId}">${icon("link")}绑定到此收藏</button>` : "";
        const episodeList = episodes.length ? `<div class="online-episode-list">${episodes.map((episode) => `<div class="online-episode"><span class="episode-number">${Number.isInteger(episode.sort) ? episode.sort : episode.sort.toFixed(1)}</span><div class="online-episode-copy"><strong>${escapeHtml(episode.nameCn || episode.name || "未命名")}</strong><span>${escapeHtml(episode.airdate || "放送日期未知")}${episode.duration ? ` · ${escapeHtml(episode.duration)}` : ""}</span></div></div>`).join("")}</div>` : `<p class="form-hint">${escapeHtml(episodeError || "这个条目暂时没有章节信息。")}</p>`;
        return modalFrame("Bangumi 条目", `<div class="subject-modal-hero"><div class="subject-modal-cover">${meta.image ? `<img alt="${escapeHtml(metaName(meta))}" data-cover-url="${escapeHtml(meta.image)}" />` : ""}</div><div class="subject-modal-copy"><div class="detail-kicker">${subjectTypeLabel(meta.subjectType)} · ID ${meta.bgmId}</div><h2>${escapeHtml(metaName(meta))}</h2><p class="subject-original">${escapeHtml(meta.name || "")}</p><div class="subject-facts">${facts.map((fact) => `<span class="fact-chip">${escapeHtml(fact)}</span>`).join("")}</div><div class="tag-row">${(meta.tags || []).slice(0, 10).map((tag) => `<span class="tag">${escapeHtml(tag)}</span>`).join("")}</div><div class="detail-actions"><button class="button" data-action="open-subject-page" data-id="${meta.bgmId}">${icon("external")}在浏览器打开</button>${bind}</div></div></div><section class="modal-section"><h3>简介</h3><p>${escapeHtml(meta.summary || "这个条目暂时没有简介。")}</p></section><section class="modal-section"><h3>章节与剧集</h3>${episodeList}</section>`, "", false);
      }

      async function bindSubject(id) {
        if (!ctx.state.bindingPath) return;
        const path = ctx.state.bindingPath;
        try {
          const updated = await invoke("match_local", { path, subjectId: id });
          updateItem(updated);
          ctx.state.bindingPath = null;
          closeModal();
          ctx.state.view = "library";
          renderShell();
          render(false);
          toast(`已将「${updated.title}」匹配到 ${metaName(updated.meta)}`);
        } catch (error) {
          toast(error, "error");
        }
      }

      function heading(view) {
        if (view === "online") return [s.online.keyword ? "BANGUMI SEARCH" : "BANGUMI EXPLORE", s.online.keyword ? "在线搜索" : "Bangumi 浏览"];
        return ["MOEKOO RS", view];
      }

      function renderHtml(view) {
        return view === "online" ? onlineHtml() : "";
      }

      function renderActions(view) {
        if (view === "online") {
          return `<button class="button" data-action="reload-online">${icon("refresh")}<span>${s.online.keyword ? "刷新结果" : "刷新首页"}</span></button>`;
        }
        return "";
      }

      async function activate(view) {
        if (view === "online" && !s.online.loaded) await loadOnlineHome();
      }

      async function handleAction(action, element) {
        switch (action) {
          case "reload-online":
            if (s.online.keyword) await loadOnline(s.online.keyword, s.online.type, s.online.offset);
            else await loadOnlineHome(s.online.type);
            break;
          case "online-category": await loadOnlineHome(Number(element.dataset.type)); break;
          case "online-prev":
            if (s.online.offset > 0) await loadOnline(s.online.keyword, s.online.type, Math.max(0, s.online.offset - s.online.limit));
            break;
          case "online-next":
            if (s.online.offset + s.online.limit < s.online.total) await loadOnline(s.online.keyword, s.online.type, s.online.offset + s.online.limit);
            break;
          case "view-calendar":
            s.calendar.open = !s.calendar.open;
            render(false);
            if (!s.calendar.open) break;
            if (!s.calendar.loaded) await loadCalendar();
            requestAnimationFrame(() => $("#bangumi-calendar")?.scrollIntoView({ behavior: "smooth", block: "start" }));
            break;
          case "select-calendar-day":
            s.calendar.selectedDay = Number(element.dataset.weekday);
            render(false);
            break;
          case "reload-calendar": await loadCalendar(); break;
          case "bind-item": {
            const item = ctx.state.items.find((entry) => entry.path === element.dataset.path);
            if (!item) break;
            ctx.state.bindingPath = item.path;
            ctx.state.selectedPath = item.path;
            ctx.state.view = "online";
            renderShell();
            await loadOnline(item.title, null, 0);
            break;
          }
          case "cancel-binding":
            ctx.state.bindingPath = null;
            render();
            break;
          case "bind-subject": await bindSubject(Number(element.dataset.id)); break;
          case "open-subject": await openSubject(Number(element.dataset.id)); break;
          case "open-subject-page":
            try { await invoke("open_subject", { id: Number(element.dataset.id) }); } catch (error) { toast(error, "error"); }
            break;
          case "open-login-page":
            try { await ctx.invoke("open_login_page"); } catch (error) { ctx.toast(error, "error"); }
            break;
          case "toggle-login-qr": toggleLoginQr(); break;
          case "load-login-qr": await loadLoginQr(); break;
          case "open-token-page":
            try { await ctx.invoke("open_access_token_page"); } catch (error) { ctx.toast(error, "error"); }
            break;
          case "bangumi-logout": await logoutBangumi(); break;
          default: return false;
        }
        return true;
      }

      async function handleSubmit(form) {
        if (form.id === "online-search-form") {
          const keyword = String(new FormData(form).get("keyword") || "").trim();
          await loadOnline(keyword, s.online.type, 0);
          return true;
        }
        if (form.id === "access-token-form") {
          await saveAccessToken(form);
          return true;
        }
        if (form.id === "bind-form") {
          const id = Number(new FormData(form).get("subjectId"));
          if (!Number.isSafeInteger(id) || id <= 0) {
            toast("请输入有效的 Bangumi ID", "error");
            return true;
          }
          try {
            updateItem(await invoke("match_local", { path: form.dataset.path, subjectId: id }));
            render();
            toast("已按 Bangumi ID 绑定");
          } catch (error) {
            toast(error, "error");
          }
          return true;
        }
        return false;
      }

      return {
        views: ["online"], heading, renderHtml, renderActions,
        activate, handleAction, handleSubmit,
        modalHtml: (type) => type === "subject" ? subjectModal() : "",
        auth: {
          id: "bangumi",
          label: "Bangumi",
          icon: "compass",
          description: "条目资料、在线浏览与账号授权接口",
          capabilities: ["官方网页登录", "iPhone 扫码打开登录页", "个人访问令牌验证"],
          refresh: refreshBangumiAuth,
          accountHtml: bangumiAccountHtml,
        },
        state: s,
      };
    },
  });
})();
