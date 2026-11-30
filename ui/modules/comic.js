(() => {
  window.MoeKooModules.register({
    id: "comic",
    views: ["comic"],
    navItems: [{ view: "comic", label: "18comic", icon: "book", shortcut: "5" }],
    actions: [
      "comic-account", "comic-logout", "comic-checkin", "reload-comic",
      "comic-config", "comic-mirror-preset",
      "comic-tab", "comic-rank-tab", "comic-prev", "comic-next", "comic-open-album",
      "comic-back", "comic-back-detail", "comic-open-chapter",
      "comic-prev-page", "comic-next-page", "comic-fit-toggle",
      "comic-cache-chapter", "comic-retry-page",
    ],
    forms: ["comic-search-form", "comic-login-form", "comic-config-form"],
    modals: ["comic-config"],
    changes: ["comic-period"],
    create(ctx) {
      const defaultConfig = {
        mirror: "18comic.ink",
        mirrors: ["18comic.ink", "18comic.vip", "jmcomic-zzz.one", "jmcomic-zzz.org"],
        apiHosts: [],
        effectiveApiHosts: [],
      };
      const s = {
        tab: "week", rankTab: "manga", period: 0, periods: [], keyword: "", items: [], page: 1, pageSize: 80, hasMore: false,
        loading: false, loaded: false, request: 0, error: null, cached: false, fallbackNote: null,
        detail: null, detailLoading: false, detailRequest: 0,
        reader: null, readerLoading: false, readerRequest: 0, readerObserver: null, readerUnloadObserver: null,
        fitWidth: localStorage.getItem("moe-koo-rs-comic-fit") === "1",
        cacheLoading: false, cacheProgress: null,
        auth: null, authLoading: false, authRequest: null, loginLoading: false,
        checkinLoading: false,
        config: { ...defaultConfig },
      };
      let pageQueue = [];
      let pageActive = 0;
      let readerScrollHandler = null;
      let readerScrollRaf = 0;
      const PAGE_CONCURRENCY = 4;

      function comicUserName(auth) {
        return auth?.user?.nickname || auth?.user?.username || auth?.user?.name || "18comic 用户";
      }

      function comicItemId(item) {
        return String(item?.id ?? item?.albumId ?? "");
      }

      function comicCover(item) {
        return item?.coverUrl || item?.cover_url || item?.cover || "";
      }

      function comicTabLabel() {
        return s.tab === "month" ? "每月必看" : "每周必看";
      }

      function comicMirror() {
        return s.config?.mirror || "18comic.ink";
      }

      function comicCoverUrl(id) {
        return `https://cdn-msp.${comicMirror()}/media/albums/${id}_3x4.jpg`;
      }

      function comicConfigModal() {
        const mirror = comicMirror();
        const presets = (s.config.mirrors || defaultConfig.mirrors)
          .map((candidate) => `<button type="button" class="filter-pill ${candidate === mirror ? "active" : ""}" data-action="comic-mirror-preset" data-mirror="${escapeHtml(candidate)}">${escapeHtml(candidate)}</button>`)
          .join("");
        const effective = (s.config.effectiveApiHosts || []).join(", ");
        return modalFrame(
          "18comic 线路设置",
          `<div class="settings-intro"><span class="settings-intro-icon">${icon("link")}</span><div><strong>镜像站与 API 节点</strong><p>18comic.ink 无法访问时，换成可用的禁漫镜像域名。镜像站和 API 节点分开配置。</p></div></div>
          <form id="comic-config-form" class="form-stack">
            <label><span class="form-label">禁漫镜像网址</span><input class="text-input" name="mirror" value="${escapeHtml(mirror)}" placeholder="18comic.ink" maxlength="512" /></label>
            <div class="filter-pills comic-mirror-presets">${presets}</div>
            <p class="form-hint">用于封面 CDN（<span class="comic-code">cdn-msp.&lt;域名&gt;</span>）和相对图片地址。可填域名或完整网址，例如 18comic.vip 或 https://jmcomic-zzz.one。</p>
            <label><span class="form-label">API 节点（可选）</span><input class="text-input" name="apiHosts" value="${escapeHtml((s.config.apiHosts || []).join(", "))}" placeholder="留空自动发现" maxlength="2048" /></label>
            <p class="form-hint">逗号或空格分隔，例如 www.cdnhjk.net, www.cdngwc.net。留空时启动后自动读取官方加密节点，并回退到内置备用节点。</p>
            <p class="form-hint">当前生效：${escapeHtml(effective || "自动发现中")}</p>
          </form>`,
          `<button class="button" data-action="close-modal">取消</button><button class="button primary" type="submit" form="comic-config-form">${icon("check")}保存线路</button>`,
          false,
          "comic-config-modal",
        );
      }

      async function loadComicConfig() {
        try {
          s.config = await invoke("comic_config");
        } catch {
          s.config = { ...defaultConfig };
        }
        if (ctx.state.view === "comic" && !s.reader) render(false);
      }

      async function openComicConfig() {
        await loadComicConfig();
        openModal("comic-config");
      }

      async function saveComicConfig(form) {
        const data = new FormData(form);
        const mirror = String(data.get("mirror") || "").trim();
        const apiHosts = String(data.get("apiHosts") || "")
          .split(/[\s,]+/)
          .map((host) => host.trim())
          .filter(Boolean);
        const button = $('button[form="comic-config-form"]');
        setBusy(button, true);
        try {
          s.config = await invoke("comic_save_config", { mirror, apiHosts });
          closeModal();
          s.items.forEach((item) => {
            if (item.id) item.coverUrl = comicCoverUrl(item.id);
          });
          if (s.detail?.id) s.detail.coverUrl = comicCoverUrl(s.detail.id);
          if (!s.reader) render(false);
          toast(`18comic 线路已更新：${s.config.mirror}`);
        } catch (error) {
          toast(error, "error");
        } finally {
          setBusy(button, false);
        }
      }

      function comicTitle() {
        if (s.keyword) return `“${escapeHtml(s.keyword)}”的搜索结果`;
        return s.tab === "month" ? "每月必看" : "每周必看";
      }

      function comicPeriodLabel(entry) {
        const raw = String(entry?.time || entry?.title || "").replace(/\s+/g, " ").trim();
        const match = raw.match(/第\s*(\d+)\s*期\s*(?:([\d.]+\s*[-–]\s*[\d.]+))?/);
        if (match) return `第${match[1]}期${match[2] ? ` · ${match[2]}` : ""}`;
        return raw || `第 ${entry?.value ?? ""} 期`;
      }

      function comicPeriodInfo() {
        const entry = s.periods.find((period) => Number(period.value) === Number(s.period));
        return entry ? comicPeriodLabel(entry) : "";
      }

      function comicAccountCardHtml() {
        const user = s.auth?.user;
        const connected = s.auth?.state === "connected" && user;
        return `<button class="comic-account-card" data-action="comic-account">
          <span class="comic-account-avatar">${icon(connected ? "check" : "user")}</span>
          <span class="comic-account-copy"><strong>${escapeHtml(connected ? comicUserName(s.auth) : "连接 18comic 账号")}</strong><small>${escapeHtml(s.auth?.error || (connected ? "登录后可使用每日签到" : "账号独立于 Bangumi / ASMR"))}</small></span>
          ${icon("chevron-right")}
        </button>`;
      }

      function comicHeroHtml() {
        return `<section class="comic-hero">
          <div class="comic-hero-copy"><span class="comic-kicker">18COMIC · PERMANENT CACHE</span><h2>每周必看、每月必看与漫画阅读</h2><p>浏览站点每周必看、每月必看并搜索作品；章节图片下载后永久保存在本地，只有点击刷新才会重新获取。</p><div class="comic-trust-row"><span>${icon("book")}每周 / 每月必看</span><span>${icon("search")}站内搜索</span><span>${icon("check")}永久图片缓存</span><span>${icon("user")}登录与签到</span></div></div>
          <div class="comic-hero-side">${comicAccountCardHtml()}<button class="button" data-action="comic-checkin" ${s.checkinLoading || s.auth?.state !== "connected" ? "disabled" : ""}>${icon("check")}${s.checkinLoading ? "签到中…" : "每日签到"}</button></div>
        </section>`;
      }

      function comicCard(item) {
        const id = comicItemId(item);
        const title = item.title || "未命名作品";
        const meta = [item.author, item.category].filter(Boolean).join(" · ") || "18comic 作品";
        const stats = [
          item.likes ? `♥ ${number(item.likes)}` : "",
          item.views ? `阅读 ${number(item.views)}` : "",
          item.comments ? `评论 ${number(item.comments)}` : "",
        ].filter(Boolean).join(" · ");
        const tags = (item.tags || []).slice(0, 4).join(" / ");
        return `<article class="comic-work-card" tabindex="0" role="button" data-action="comic-open-album" data-id="${escapeHtml(id)}" aria-label="查看 ${escapeHtml(title)}">
          <div class="comic-work-cover"><div class="comic-cover-fallback">${icon("book")}</div>${comicCover(item) ? `<img alt="" loading="lazy" data-cover-url="${escapeHtml(comicCover(item))}" />` : ""}<span class="comic-cover-badge">${escapeHtml(s.keyword ? "搜索" : comicTabLabel())}</span></div>
          <div class="comic-work-copy"><strong title="${escapeHtml(title)}">${escapeHtml(title)}</strong><span>${escapeHtml(meta)}</span>${stats ? `<span class="comic-work-stats">${escapeHtml(stats)}</span>` : ""}${tags ? `<span class="comic-work-tags">${escapeHtml(tags)}</span>` : ""}</div>
        </article>`;
      }

      function comicRankingControls() {
        const isMonth = s.tab === "month";
        const rankTabs = [["manga", "日漫"], ...(isMonth ? [["hanman", "韓漫"]] : []), ["another", "其他"]]
          .map(([value, label]) => `<button class="comic-tab ${s.rankTab === value ? "active" : ""}" data-action="comic-rank-tab" data-rank-tab="${value}">${label}</button>`)
          .join("");
        const periods = s.periods.length
          ? s.periods.map((entry) => `<option value="${Number(entry.value)}" title="${escapeHtml(entry.time || entry.title || "")}" ${Number(entry.value) === Number(s.period) ? "selected" : ""}>${escapeHtml(comicPeriodLabel(entry))}</option>`).join("")
          : `<option value="0">当前期</option>`;
        return `<div class="comic-toolbar-top">
          <div class="comic-tabs" role="tablist"><button class="comic-tab ${isMonth ? "" : "active"}" data-action="comic-tab" data-tab="week">${icon("calendar")}每周必看</button><button class="comic-tab ${isMonth ? "active" : ""}" data-action="comic-tab" data-tab="month">${icon("star")}每月必看</button></div>
          <label class="comic-period-select" title="选择榜单期数">${icon("calendar")}<select id="comic-period" aria-label="选择榜单期数">${periods}</select></label>
          <div class="comic-tabs comic-rank-tabs" role="tablist">${rankTabs}</div>
        </div>`;
      }

      function comicBrowseHtml() {
        const isRanking = !s.keyword;
        const cards = s.items.length
          ? `<section class="comic-work-grid">${s.items.map(comicCard).join("")}</section>`
          : s.loading || (!s.loaded && !s.error)
            ? skeletonGrid(10)
            : `<section class="empty-state"><div class="empty-illustration">${icon("book")}</div><h2>没有找到漫画</h2><p>${s.tab === "week" ? "这一期的每周必看可能还没更新，换一期或切到每月必看再试。" : "换一个关键词，或切换榜单分类再试。"}</p></section>`;
        const headingRight = isRanking
          ? ""
          : `<div class="pagination"><button class="icon-button" data-action="comic-prev" ${s.page > 1 && !s.loading ? "" : "disabled"} aria-label="上一页">${icon("chevron-left")}</button><span>${s.page}</span><button class="icon-button" data-action="comic-next" ${s.hasMore && !s.loading ? "" : "disabled"} aria-label="下一页">${icon("chevron-right")}</button></div>`;
        const periodInfo = comicPeriodInfo();
        const subtitle = isRanking
          ? [periodInfo, `${s.items.length} 部作品`, `共 ${s.periods.length} 期历史`, s.cached ? "本地缓存" : ""].filter(Boolean).join(" · ")
          : `第 ${s.page} 页 · ${s.hasMore ? "还有更多" : "已是最后一页"}${s.cached ? " · 本地缓存" : ""}`;
        return `${comicHeroHtml()}
          <section class="comic-filter-panel">${isRanking ? comicRankingControls() : ""}<form id="comic-search-form" class="comic-search-row"><label class="search-field">${icon("search")}<input name="keyword" type="search" placeholder="搜索标题、作者或 JM 号…" value="${escapeHtml(s.keyword)}" /></label><button class="button primary" type="submit">${icon("search")}搜索</button></form></section>
          ${s.error ? onlineErrorBanner(s.error, "reload-comic") : ""}
          <div class="section-heading"><div><h2>${comicTitle()}</h2><p>${escapeHtml(subtitle)}</p></div>${headingRight}</div>${cards}
          <p class="comic-privacy-note">${icon("clock")}浏览、搜索、作品、章节与图片都会永久缓存；不会因启动或时间自动删除，只有手动刷新才会更新。</p>`;
      }

      function comicDetailHtml() {
        const album = s.detail || {};
        const chapters = album.chapters || [];
        const tags = (album.tags || []).slice(0, 12);
        const facts = [
          chapters.length ? `${chapters.length} 个章节` : "",
          album.cached ? "本地缓存" : "",
        ].filter(Boolean);
        return `<button class="comic-back" data-action="comic-back">${icon("chevron-left")}返回漫画列表</button>
          <section class="comic-detail-hero"><div class="comic-detail-cover"><div class="comic-cover-fallback">${icon("book")}</div>${comicCover(album) ? `<img alt="" data-cover-url="${escapeHtml(comicCover(album))}" />` : ""}</div><div class="comic-detail-copy"><span class="comic-kicker">18COMIC #${escapeHtml(album.id || "")}</span><h2>${escapeHtml(album.title || "未命名作品")}</h2><p class="comic-original-title">${escapeHtml(album.author || "作者未知")}</p><div class="subject-facts">${facts.map((fact) => `<span class="fact-chip">${escapeHtml(fact)}</span>`).join("")}</div><p class="comic-description">${escapeHtml(album.description || "选择章节开始阅读。章节图片会自动下载、还原并永久保存在应用数据目录。")}</p>${tags.length ? `<div class="tag-row">${tags.map((tag) => `<span class="tag">${escapeHtml(tag)}</span>`).join("")}</div>` : ""}</div></section>
          <section class="comic-chapter-section"><div class="section-heading"><div><h2>章节</h2><p>打开章节后图片会立即永久缓存；也可以一次缓存整章。</p></div><span class="section-note">${chapters.length} CHAPTERS</span></div><div class="comic-chapter-list">${chapters.length ? chapters.map((chapter) => `<button class="comic-chapter" data-action="comic-open-chapter" data-id="${escapeHtml(chapter.id)}" data-title="${escapeHtml(chapter.title)}"><span class="comic-chapter-order">${String(chapter.order || "").padStart(2, "0")}</span><span class="comic-chapter-copy"><strong>${escapeHtml(chapter.title || `第 ${chapter.order} 话`)}</strong><small>点击阅读 · 下载后永久缓存</small></span>${icon("chevron-right")}</button>`).join("") : '<div class="inline-empty">此作品暂时没有可读取的章节。</div>'}</div></section>`;
      }

      function comicPageHtml(index) {
        return `<div class="comic-page" data-page-index="${index}"><div class="comic-page-placeholder">${icon("download")}<span>第 ${index + 1} 页 · 正在读取缓存</span></div><img alt="第 ${index + 1} 页" data-comic-page="${index}" data-chapter-id="${escapeHtml(s.reader?.chapter?.id || "")}" /></div>`;
      }

      function comicReaderHtml() {
        const reader = s.reader;
        const chapter = reader?.chapter || {};
        const pages = reader?.pageCount
          ? Array.from({ length: reader.pageCount }, (_, index) => comicPageHtml(index)).join("")
          : `<div class="inline-empty">正在读取章节图片列表…</div>`;
        return `<div class="comic-reader-toolbar"><button class="comic-back" data-action="comic-back-detail">${icon("chevron-left")}返回作品</button><div class="comic-reader-title"><strong>${escapeHtml(chapter.title || `第 ${chapter.order || ""} 话`)}</strong><span>${reader?.pageCount ? `${reader.pageCount} 页 · 永久缓存` : "读取中"}</span></div><div class="comic-reader-actions"><button class="icon-button" data-action="comic-prev-page" aria-label="上一页">${icon("chevron-left")}</button><span class="comic-page-indicator">1 / ${reader?.pageCount || 0}</span><button class="icon-button" data-action="comic-next-page" aria-label="下一页">${icon("chevron-right")}</button><button class="button small comic-fit-toggle ${s.fitWidth ? "active" : ""}" data-action="comic-fit-toggle" aria-pressed="${s.fitWidth}">${icon("fullscreen")}<span>${s.fitWidth ? "适合宽度" : "原始大小"}</span></button><span class="comic-cache-progress">${s.cacheProgress ? `缓存中 ${s.cacheProgress.cached}/${s.cacheProgress.total}` : ""}</span><button class="button small" data-action="comic-cache-chapter" data-id="${escapeHtml(chapter.id || "")}" ${reader?.pageCount && !s.readerLoading && !s.cacheLoading ? "" : "disabled"}>${icon("download")}缓存本章</button><button class="button small" data-action="reload-comic" ${s.readerLoading ? "disabled" : ""}>${icon("refresh")}刷新</button></div></div>
          <section class="comic-page-list">${pages}</section>`;
      }

      function comicHtml() {
        if (s.reader) return comicReaderHtml();
        if (s.detailLoading && !s.detail) return `<div class="loading-state"><div class="loading-spinner"></div><span>正在读取 18comic 作品…</span></div>`;
        if (s.detail) return comicDetailHtml();
        return comicBrowseHtml();
      }

      async function loadComic(tab = s.tab, keyword = s.keyword, page = 1, refresh = false) {
        const request = ++s.request;
        s.tab = tab;
        s.keyword = keyword;
        s.page = page;
        s.loading = true;
        s.error = null;
        s.fallbackNote = null;
        if (ctx.state.view === "comic" && !s.reader) render(false);
        try {
          const result = keyword
            ? await invoke("comic_search", { keyword, page, refresh })
            : await invoke("comic_ranking", { kind: tab, tab: s.rankTab, period: s.period, refresh });
          if (request !== s.request) return;
          s.items = result.items || [];
          if (keyword) {
            s.page = Number(result.page || page);
            s.pageSize = Number(result.pageSize || s.pageSize);
            s.hasMore = Boolean(result.hasMore);
          } else {
            s.periods = result.periods || s.periods;
            s.period = Number(result.period ?? s.period);
            s.page = 1;
            s.hasMore = false;
          }
          s.cached = Boolean(result.cached);
          s.loaded = true;
        } catch (error) {
          if (request !== s.request) return;
          s.items = [];
          s.hasMore = false;
          s.error = String(error);
        } finally {
          if (request === s.request) {
            s.loading = false;
            if (ctx.state.view === "comic" && !s.reader) render(false);
          }
        }
      }

      async function openComicAlbum(id, refresh = false) {
        const albumId = String(id ?? "").trim();
        if (!albumId || albumId.length > 64) return;
        const request = ++s.detailRequest;
        s.detailLoading = true;
        s.reader = null;
        ++s.readerRequest;
        s.error = null;
        render(false);
        try {
          const detail = await invoke("comic_detail", { albumId, refresh });
          if (request !== s.detailRequest) return;
          s.detail = detail;
        } catch (error) {
          if (request !== s.detailRequest) return;
          s.detail = null;
          toast(error, "error");
        } finally {
          if (request === s.detailRequest) {
            s.detailLoading = false;
            if (ctx.state.view === "comic") render(false);
          }
        }
      }

      async function openComicChapter(id, title, refresh = false) {
        const chapterId = String(id ?? "").trim();
        if (!chapterId || chapterId.length > 64) return;
        const request = ++s.readerRequest;
        s.readerLoading = true;
        s.reader = { chapter: { id: chapterId, title: title || "章节" }, pageCount: 0, refresh: Boolean(refresh) };
        render(false);
        try {
          const chapter = await invoke("comic_chapter", { chapterId, refresh });
          if (request !== s.readerRequest) return;
          s.reader = {
            chapter: { id: chapterId, title: title || "章节" },
            pageCount: Number(chapter.pageCount || 0),
            refresh: Boolean(refresh),
          };
        } catch (error) {
          if (request !== s.readerRequest) return;
          s.reader = null;
          toast(error, "error");
        } finally {
          if (request === s.readerRequest) {
            s.readerLoading = false;
            if (ctx.state.view === "comic") render(false);
          }
        }
      }

      function markComicPageError(image, index, chapterId) {
        const page = image.closest(".comic-page");
        image.dataset.loading = "false";
        page?.classList.add("error");
        const placeholder = $(".comic-page-placeholder", page);
        if (placeholder) {
          placeholder.innerHTML = `<span>第 ${index + 1} 页加载失败</span><button class="button small" data-action="comic-retry-page" data-chapter-id="${escapeHtml(chapterId)}" data-index="${index}">重试</button>`;
          hydrateIcons(placeholder);
        }
      }

      function fitComicPageWidth(image) {
        const page = image.closest(".comic-page");
        if (!page || !image.naturalWidth) return;
        page.dataset.naturalWidth = String(image.naturalWidth);
        page.style.aspectRatio = `${image.naturalWidth} / ${image.naturalHeight}`;
        const available = page.parentElement?.clientWidth || 940;
        const width = s.fitWidth
          ? Math.min(available, 940)
          : Math.min(image.naturalWidth, available, 940);
        page.style.width = `${width}px`;
      }

      function applyComicFitWidth() {
        $$(".comic-page").forEach((page) => {
          const natural = Number(page.dataset.naturalWidth || 0);
          if (!natural) return;
          const available = page.parentElement?.clientWidth || 940;
          const width = s.fitWidth ? Math.min(available, 940) : Math.min(natural, available, 940);
          page.style.width = `${width}px`;
        });
      }

      function currentComicPageIndex() {
        const root = $("#view-root");
        if (!root) return 0;
        const rect = root.getBoundingClientRect();
        const x = rect.left + rect.width / 2;
        const y = rect.top + Math.min(rect.height * 0.5, 360);
        const page = document.elementFromPoint(x, y)?.closest(".comic-page");
        if (page) return Number(page.dataset.pageIndex || 0);
        for (const candidate of $$(".comic-page")) {
          const bounds = candidate.getBoundingClientRect();
          if (bounds.top <= y && bounds.bottom >= y) return Number(candidate.dataset.pageIndex || 0);
        }
        return 0;
      }

      function updateComicPageIndicator() {
        const indicator = $(".comic-page-indicator");
        if (!indicator) return;
        const total = Number(s.reader?.pageCount || 0);
        const index = Math.min(currentComicPageIndex(), Math.max(total - 1, 0));
        indicator.textContent = `${total ? index + 1 : 0} / ${total}`;
      }

      function scrollToComicPage(index) {
        const pages = $$(".comic-page");
        if (!pages.length) return;
        const target = pages[Math.max(0, Math.min(index, pages.length - 1))];
        const root = $("#view-root");
        if (!root) return;
        const toolbar = $(".comic-reader-toolbar");
        const gap = (toolbar?.offsetHeight || 60) + 10;
        const top = target.getBoundingClientRect().top - root.getBoundingClientRect().top + root.scrollTop - gap;
        root.scrollTo({ top: Math.max(0, top), behavior: "auto" });
        requestAnimationFrame(updateComicPageIndicator);
      }

      function detachComicReaderScroll() {
        const root = $("#view-root");
        if (root && readerScrollHandler) root.removeEventListener("scroll", readerScrollHandler);
        if (readerScrollRaf) cancelAnimationFrame(readerScrollRaf);
        readerScrollRaf = 0;
      }

      function attachComicReaderScroll() {
        const root = $("#view-root");
        if (!root) return;
        if (!readerScrollHandler) {
          readerScrollHandler = () => {
            if (readerScrollRaf) return;
            readerScrollRaf = requestAnimationFrame(() => {
              readerScrollRaf = 0;
              updateComicPageIndicator();
            });
          };
        }
        root.removeEventListener("scroll", readerScrollHandler);
        root.addEventListener("scroll", readerScrollHandler, { passive: true });
      }

      async function loadComicPage(image) {
        if (!image || image.dataset.loading === "true" || image.classList.contains("loaded")) return;
        const chapterId = image.dataset.chapterId;
        const index = Number(image.dataset.comicPage);
        if (!chapterId || !Number.isInteger(index) || index < 0) return;
        image.dataset.loading = "true";
        const page = image.closest(".comic-page");
        page?.classList.remove("error");
        const placeholderLabel = page?.querySelector(".comic-page-placeholder span");
        if (placeholderLabel) placeholderLabel.textContent = `第 ${index + 1} 页 · 正在读取缓存`;
        try {
          const result = await invoke("comic_page", {
            chapterId,
            index,
            refresh: Boolean(s.reader?.refresh),
          });
          if (ctx.state.view !== "comic" || s.reader?.chapter?.id !== chapterId) return;
          const markLoaded = () => {
            image.dataset.loading = "false";
            fitComicPageWidth(image);
            image.classList.add("loaded");
            page?.classList.add("loaded");
            updateComicPageIndicator();
          };
          image.addEventListener("error", () => markComicPageError(image, index, chapterId), { once: true });
          image.src = result.url;
          if (image.complete && image.naturalWidth > 0) markLoaded();
          else image.addEventListener("load", markLoaded, { once: true });
        } catch (error) {
          // CDN 偶发超时/限流时自动再试一次，第二次失败才显示重试按钮。
          if (image.isConnected && image.dataset.retried !== "true") {
            image.dataset.retried = "true";
            setTimeout(() => {
              if (!image.isConnected) return;
              image.dataset.loading = "false";
              enqueueComicPage(image);
            }, 700);
            return;
          }
          markComicPageError(image, index, chapterId);
        }
      }

      function unloadComicPage(image) {
        if (!image || image.dataset.loading === "true" || !image.getAttribute("src")) return;
        const page = image.closest(".comic-page");
        const index = Number(image.dataset.comicPage) || 0;
        image.removeAttribute("src");
        image.classList.remove("loaded");
        page?.classList.remove("loaded");
        image.dataset.loading = "false";
        delete image.dataset.retried;
        const label = page?.querySelector(".comic-page-placeholder span");
        if (label) label.textContent = `第 ${index + 1} 页 · 已释放内存`;
        s.readerObserver?.observe(image);
      }

      function pumpComicPages() {
        while (pageActive < PAGE_CONCURRENCY && pageQueue.length) {
          const image = pageQueue.shift();
          if (!image.isConnected) continue;
          pageActive += 1;
          loadComicPage(image).catch(() => {}).finally(() => {
            pageActive -= 1;
            pumpComicPages();
          });
        }
      }

      function enqueueComicPage(image) {
        if (!image) return;
        pageQueue.push(image);
        pumpComicPages();
      }

      function clearComicPageQueue() {
        pageQueue = [];
      }

      function mountComicReader() {
        if (s.readerObserver) {
          s.readerObserver.disconnect();
          s.readerObserver = null;
        }
        if (s.readerUnloadObserver) {
          s.readerUnloadObserver.disconnect();
          s.readerUnloadObserver = null;
        }
        const images = $$("img[data-comic-page]");
        if (!images.length) return;
        if (!("IntersectionObserver" in window)) {
          images.forEach(enqueueComicPage);
          attachComicReaderScroll();
          updateComicPageIndicator();
          return;
        }
        s.readerObserver = new IntersectionObserver((entries) => {
          entries.forEach((entry) => {
            if (!entry.isIntersecting) return;
            s.readerObserver?.unobserve(entry.target);
            enqueueComicPage(entry.target);
          });
        }, { rootMargin: "900px" });
        images.forEach((image) => s.readerObserver.observe(image));
        s.readerUnloadObserver = new IntersectionObserver((entries) => {
          entries.forEach((entry) => {
            if (entry.isIntersecting) return;
            unloadComicPage(entry.target.querySelector("img[data-comic-page]"));
          });
        }, { rootMargin: "2500px 0px" });
        $$(".comic-page").forEach((page) => s.readerUnloadObserver.observe(page));
        attachComicReaderScroll();
        updateComicPageIndicator();
      }

      async function loadComicAuth() {
        if (s.authLoading) return s.authRequest;
        s.authLoading = true;
        s.authRequest = (async () => {
          try {
            s.auth = await invoke("auth_provider_status", { provider: "comic" });
            ctx.updateAuthStatus(s.auth);
          } catch (error) {
            s.auth = { provider: "comic", state: "error", tokenStored: false, user: null, error: String(error), checkedAt: null };
            ctx.updateAuthStatus(s.auth);
          } finally {
            s.authLoading = false;
            s.authRequest = null;
            if (ctx.state.view === "comic" && !s.reader) render(false);
          }
          return s.auth;
        })();
        return s.authRequest;
      }

      async function loginComic(form) {
        if (s.loginLoading) return;
        const data = new FormData(form);
        const username = String(data.get("username") || "").trim();
        const password = String(data.get("password") || "");
        if (!username || !password) {
          toast("请输入 18comic 账号和密码", "error");
          return;
        }
        s.loginLoading = true;
        const button = $('button[type="submit"]', form);
        setBusy(button, true);
        try {
          s.auth = await invoke("comic_login", { username, password });
          form.reset();
          ctx.updateAuthStatus(s.auth);
          ctx.toast(`已登录 18comic：${comicUserName(s.auth)}`);
          if (ctx.state.view === "comic" && !s.reader) render(false);
        } catch (error) {
          s.auth = { ...(s.auth || {}), error: String(error) };
          ctx.renderAccountPanel();
          toast(error, "error");
        } finally {
          s.loginLoading = false;
          const passwordInput = $('input[name="password"]', form);
          if (passwordInput) passwordInput.value = "";
          setBusy(button, false);
        }
      }

      async function logoutComic() {
        try {
          s.auth = await invoke("auth_logout", { provider: "comic" });
          ctx.updateAuthStatus(s.auth);
          if (ctx.state.view === "comic" && !s.reader) render(false);
          toast("已退出 18comic，已下载的漫画缓存不受影响");
        } catch (error) { toast(error, "error"); }
      }

      async function checkinComic() {
        if (s.checkinLoading) return;
        s.checkinLoading = true;
        renderActions();
        ctx.renderAccountPanel();
        if (ctx.state.view === "comic" && !s.reader) render(false);
        try {
          const result = await invoke("comic_checkin");
          const message = result?.already ? `今日已签到：${result.message || "无需重复签到"}` : `签到成功：${result?.message || "已完成"}`;
          toast(message);
          s.auth = await invoke("auth_provider_status", { provider: "comic" });
          ctx.updateAuthStatus(s.auth);
        } catch (error) {
          toast(error, "error");
        } finally {
          s.checkinLoading = false;
          ctx.renderAccountPanel();
          if (ctx.state.view === "comic" && !s.reader) render(false);
        }
      }

      async function refreshComic() {
        if (s.reader) {
          await openComicChapter(s.reader.chapter.id, s.reader.chapter.title, true);
        } else if (s.detail) {
          await openComicAlbum(s.detail.id, true);
        } else {
          await loadComic(s.tab, s.keyword, s.page, true);
        }
      }

      function updateCacheProgress() {
        const element = document.querySelector(".comic-cache-progress");
        if (!element) return;
        element.textContent = s.cacheProgress
          ? `缓存中 ${s.cacheProgress.cached}/${s.cacheProgress.total}`
          : "";
      }

      async function cacheComicChapter(chapterId) {
        if (!chapterId || s.cacheLoading) return;
        const button = $(`[data-action="comic-cache-chapter"][data-id="${CSS.escape(chapterId)}"]`);
        s.cacheLoading = true;
        s.cacheProgress = { cached: 0, total: Number(s.reader?.pageCount || 0) };
        updateCacheProgress();
        setBusy(button, true);
        const timer = setInterval(async () => {
          try {
            const info = await invoke("comic_chapter", { chapterId, refresh: false });
            const cached = (info.pages || []).filter((page) => page.cached).length;
            s.cacheProgress = { cached, total: Number(info.pageCount || 0) };
            updateCacheProgress();
          } catch {
            // 轮询失败不影响后台缓存任务本身。
          }
        }, 900);
        try {
          const result = await invoke("comic_cache_chapter", { chapterId });
          s.cacheProgress = { cached: Number(result.cached || 0), total: Number(result.total || 0) };
          updateCacheProgress();
          toast(`已永久缓存 ${result.cached || 0} / ${result.total || 0} 页`);
        } catch (error) {
          toast(error, "error");
        } finally {
          clearInterval(timer);
          s.cacheLoading = false;
          setBusy(button, false);
          const finished = s.cacheProgress;
          setTimeout(() => {
            if (s.cacheProgress === finished) {
              s.cacheProgress = null;
              updateCacheProgress();
            }
          }, 1500);
        }
      }

      function comicAccountHtml(status) {
        const auth = s.auth?.error ? s.auth : (status || s.auth || {});
        if (auth.state === "connected" && auth.user) {
          return `<div class="account-card"><span class="account-avatar">${icon("check")}</span><span class="account-copy"><strong>${escapeHtml(comicUserName(auth))}</strong><span>18comic 账号 · 会话保存在系统凭据管理器</span></span><button class="button small" data-action="comic-logout">退出 18comic</button></div><div class="comic-account-buttons"><button class="button small" data-action="comic-checkin" ${s.checkinLoading ? "disabled" : ""}>${icon("check")}${s.checkinLoading ? "签到中…" : "每日签到"}</button></div><p class="settings-description">退出账号不会删除已永久缓存的漫画或章节图片。签到日期与奖励由 18comic 服务器判定。</p>`;
        }
        return `${auth.error ? `<p class="auth-notice error">${icon("close")}${escapeHtml(auth.error)}</p>` : ""}<div class="auth-notice">${icon("key")}<span class="auth-notice-copy">18comic 使用独立账号，不会影响 Bangumi 或 ASMR。<small>账号密码只用于登录请求；本机仅保存服务器返回的会话，不写入数据库或前端存储。</small></span></div><form id="comic-login-form" class="form-stack"><label><span class="form-label">账号</span><input class="text-input" name="username" autocomplete="username" required maxlength="160" /></label><label><span class="form-label">密码</span><input class="text-input" name="password" type="password" autocomplete="current-password" required maxlength="1024" /></label><button class="button primary" type="submit">${icon("key")}登录 18comic</button></form>${auth.tokenStored ? `<button class="button small danger" data-action="comic-logout">删除已保存会话</button>` : ""}`;
      }

      function renderActions() {
        const refreshing = s.detailLoading || s.loading || s.readerLoading;
        return `<button class="button" data-action="reload-comic" ${refreshing ? "disabled" : ""}>${icon("refresh")}<span>${s.reader ? "刷新章节" : s.detail ? "刷新作品" : "刷新"}</span></button><button class="button" data-action="comic-config" title="当前镜像：${escapeHtml(comicMirror())}">${icon("link")}<span>线路</span></button>`;
      }

      async function loadInitialComic() {
        await loadComic(s.tab, s.keyword, 1, false);
      }

      async function activate() {
        const authTask = s.auth ? null : loadComicAuth();
        const configTask = loadComicConfig();
        if (!s.detail && !s.loaded && !s.loading) await loadInitialComic();
        await Promise.all([authTask, configTask].filter(Boolean));
      }

      function deactivate() {
        clearComicPageQueue();
        detachComicReaderScroll();
        if (s.readerObserver) {
          s.readerObserver.disconnect();
          s.readerObserver = null;
        }
        if (s.readerUnloadObserver) {
          s.readerUnloadObserver.disconnect();
          s.readerUnloadObserver = null;
        }
      }

      function resetReader() {
        s.reader = null;
        ++s.readerRequest;
        s.readerLoading = false;
        clearComicPageQueue();
        detachComicReaderScroll();
        if (s.readerObserver) {
          s.readerObserver.disconnect();
          s.readerObserver = null;
        }
        if (s.readerUnloadObserver) {
          s.readerUnloadObserver.disconnect();
          s.readerUnloadObserver = null;
        }
      }

      async function handleAction(action, element) {
        switch (action) {
          case "comic-account": ctx.openAccountCenter("comic"); break;
          case "comic-logout": await logoutComic(); break;
          case "comic-checkin": await checkinComic(); break;
          case "comic-config": await openComicConfig(); break;
          case "comic-mirror-preset": {
            const input = $('#comic-config-form input[name="mirror"]');
            if (input) input.value = element.dataset.mirror || "";
            $$(".comic-mirror-presets .filter-pill").forEach((button) => {
              button.classList.toggle("active", button === element);
            });
            break;
          }
          case "reload-comic": await refreshComic(); break;
          case "comic-tab": {
            const tab = element.dataset.tab === "month" ? "month" : "week";
            s.period = 0;
            s.periods = [];
            if (tab !== "month" && s.rankTab === "hanman") s.rankTab = "manga";
            await loadComic(tab, "", 1, false);
            break;
          }
          case "comic-rank-tab": {
            s.rankTab = element.dataset.rankTab === "hanman" || element.dataset.rankTab === "another" ? element.dataset.rankTab : "manga";
            if (s.rankTab === "hanman" && s.tab !== "month") s.rankTab = "manga";
            await loadComic(s.tab, "", 1, false);
            break;
          }
          case "comic-prev": if (s.page > 1) await loadComic(s.tab, s.keyword, s.page - 1, false); break;
          case "comic-next": if (s.hasMore) await loadComic(s.tab, s.keyword, s.page + 1, false); break;
          case "comic-prev-page": scrollToComicPage(currentComicPageIndex() - 1); break;
          case "comic-next-page": scrollToComicPage(currentComicPageIndex() + 1); break;
          case "comic-fit-toggle": {
            s.fitWidth = !s.fitWidth;
            localStorage.setItem("moe-koo-rs-comic-fit", s.fitWidth ? "1" : "0");
            applyComicFitWidth();
            element.classList.toggle("active", s.fitWidth);
            element.setAttribute("aria-pressed", String(s.fitWidth));
            const label = element.querySelector("span");
            if (label) label.textContent = s.fitWidth ? "适合宽度" : "原始大小";
            updateComicPageIndicator();
            break;
          }
          case "comic-open-album": await openComicAlbum(element.dataset.id); break;
          case "comic-back":
            s.detail = null;
            ++s.detailRequest;
            resetReader();
            render(false);
            break;
          case "comic-back-detail":
            resetReader();
            render(false);
            break;
          case "comic-open-chapter":
            await openComicChapter(element.dataset.id, element.dataset.title, false);
            break;
          case "comic-cache-chapter": await cacheComicChapter(element.dataset.id || s.reader?.chapter?.id); break;
          case "comic-retry-page": {
            const chapterId = element.dataset.chapterId;
            const index = Number(element.dataset.index);
            const image = $(`img[data-comic-page="${index}"][data-chapter-id="${CSS.escape(chapterId)}"]`);
            if (image) {
              image.dataset.loading = "false";
              delete image.dataset.retried;
              enqueueComicPage(image);
            }
            break;
          }
          default: return false;
        }
        return true;
      }

      async function handleChange(target) {
        if (target.id === "comic-period") {
          s.period = Number(target.value) || 0;
          await loadComic(s.tab, "", 1, false);
          return true;
        }
        return false;
      }
      async function handleSubmit(form) {
        if (form.id === "comic-search-form") {
          const keyword = String(new FormData(form).get("keyword") || "").trim();
          await loadComic(s.tab, keyword, 1, false);
          return true;
        }
        if (form.id === "comic-login-form") {
          await loginComic(form);
          return true;
        }
        if (form.id === "comic-config-form") {
          await saveComicConfig(form);
          return true;
        }
        return false;
      }

      return {
        views: ["comic"],
        heading: () => ["PERMANENT MANGA CACHE", "18comic"],
        renderHtml: comicHtml,
        renderActions,
        mount: mountComicReader,
        activate,
        deactivate,
        handleAction,
        handleSubmit,
        handleChange,
        modalHtml: (type) => type === "comic-config" ? comicConfigModal() : "",
        auth: {
          id: "comic",
          label: "18comic",
          icon: "book",
          description: "每周必看 / 每月必看、站内搜索、账号登录与签到",
          capabilities: ["独立账号密码登录", "仅保存服务端会话", "漫画图片永久缓存"],
          refresh: loadComicAuth,
          accountHtml: comicAccountHtml,
        },
        state: s,
        openAlbum: openComicAlbum,
        openChapter: openComicChapter,
        refresh: refreshComic,
      };
    },
  });
})();
