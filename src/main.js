const invoke = window.__TAURI__.invoke;
const appWindow = window.__TAURI__.window.appWindow;

// DOM Elements
const tabsContainer = document.getElementById('tabsContainer');
const newTabBtn = document.getElementById('newTabBtn');
const viewportContainer = document.getElementById('viewportContainer');
const aetherOverlay = document.getElementById('aetherOverlay');

const addressInput = document.getElementById('addressInput');
const backBtn = document.getElementById('backBtn');
const forwardBtn = document.getElementById('forwardBtn');
const reloadBtn = document.getElementById('reloadBtn');
const homeBtn = document.getElementById('homeBtn');
const bookmarkBtn = document.getElementById('bookmarkBtn');
const protocolBadge = document.getElementById('protocolBadge');

const engineToggle = document.getElementById('engineToggle');
const aetherIndicator = document.querySelector('.engine-indicator.aether');
const chromiumIndicator = document.querySelector('.engine-indicator.chromium');
const renderingModeBadge = document.getElementById('renderingModeBadge');

const menuBtn = document.getElementById('menuBtn');
const settingsPanel = document.getElementById('settingsPanel');
const closeSettings = document.getElementById('closeSettings');
const toggleBookmarksBar = document.getElementById('toggleBookmarksBar');
const bookmarksBar = document.getElementById('bookmarksBar');

const downloadsBtn = document.getElementById('downloadsBtn');
const downloadsPanel = document.getElementById('downloadsPanel');
const extensionsBtn = document.getElementById('extensionsBtn');
const extensionsPanel = document.getElementById('extensionsPanel');

const notificationsContainer = document.getElementById('notificationsContainer');

// Context Menu Elements
const tabContextMenu = document.getElementById('tabContextMenu');
let contextMenuTargetId = null;

// State
let isAetherMode = true;
let tabs = [];
let activeTabId = null;
let tabIdCounter = 0;
let renderGeneration = {}; // per-tab render generation counter to cancel stale renders
let bookmarks = [
    { url: 'https://github.com', title: 'GitHub', icon: 'fa-github' },
    { url: 'https://youtube.com', title: 'YouTube', icon: 'fa-youtube' },
    { url: 'https://reddit.com', title: 'Reddit', icon: 'fa-reddit-alien' },
    { url: 'https://figma.com', title: 'Figma', icon: 'fa-figma' }
];

// Initialize
function init() {
    renderBookmarks();
    createNewTab('https://wikipedia.org');
    setupEventListeners();
}

// Tab Management
function createNewTab(url = 'https://duckduckgo.com') {
    const id = `tab-${tabIdCounter++}`;
    const newTab = {
        id,
        history: [url],
        currentIndex: 0,
        title: 'Loading...',
        favicon: 'fa-globe',
        svgContent: null,   // cached SVG for this tab (Aether mode)
        renderedUrl: null,  // URL the cached SVG was rendered for
        chromiumFallback: false,
    };
    
    tabs.push(newTab);
    
    // Create iframe
    const iframe = document.createElement('iframe');
    iframe.id = `iframe-${id}`;
    viewportContainer.appendChild(iframe);
    
    // Switch to new tab
    switchTab(id);
    navigateTab(id, url);
    renderTabs();
}

function switchTab(id) {
    activeTabId = id;
    
    // Update active class on iframes
    document.querySelectorAll('.viewport-container iframe').forEach(frame => {
        if (frame.id === `iframe-${id}`) {
            frame.classList.add('active');
        } else {
            frame.classList.remove('active');
        }
    });
    
    const activeTab = tabs.find(t => t.id === id);
    if (activeTab) {
        updateAddressBar(activeTab.history[activeTab.currentIndex]);
        updateNavButtons(activeTab);
    }
    
    // Restore the correct viewport state for this tab
    const svgViewport = document.getElementById('aetherSvgViewport');
    if (isAetherMode && activeTab && !activeTab.chromiumFallback) {
        // Hide all iframes in Aether mode
        document.querySelectorAll('.viewport-container iframe').forEach(frame => {
            frame.style.display = 'none';
        });
        document.getElementById('aetherCanvas').style.display = 'none';
        
        if (svgViewport) {
            if (activeTab && activeTab.svgContent) {
                // Restore cached SVG for this tab
                svgViewport.style.display = 'block';
                svgViewport.innerHTML = activeTab.svgContent;
                const svgEl = svgViewport.querySelector('svg');
                if (svgEl) {
                    svgEl.style.width = '100%';
                    svgEl.style.height = 'auto';
                    svgEl.style.display = 'block';
                }
            } else {
                // No cached SVG yet — show loading or empty
                svgViewport.style.display = 'block';
                svgViewport.innerHTML = '<div style="display:flex;align-items:center;justify-content:center;height:100%;color:#888;font-family:sans-serif;font-size:14px;">Loading…</div>';
            }
        }
    } else {
        // Chromium mode: hide SVG viewport, show the correct iframe
        if (svgViewport) svgViewport.style.display = 'none';
        document.getElementById('aetherCanvas').style.display = 'none';
        document.querySelectorAll('.viewport-container iframe').forEach(frame => {
            frame.style.display = frame.id === `iframe-${id}` ? 'block' : 'none';
        });
    }
    
    renderTabs();
}

function closeTab(id, e) {
    if (e) e.stopPropagation();
    
    const index = tabs.findIndex(t => t.id === id);
    if (index !== -1) {
        tabs.splice(index, 1);
        
        // Remove iframe
        const iframe = document.getElementById(`iframe-${id}`);
        if (iframe) iframe.remove();
        
        // Clean up render generation tracking
        delete renderGeneration[id];
        
        if (tabs.length === 0) {
            createNewTab(); // Always keep one tab open
        } else if (activeTabId === id) {
            // Switch to previous tab, or next if it was the first
            const newIndex = index > 0 ? index - 1 : 0;
            switchTab(tabs[newIndex].id);
        } else {
            renderTabs();
        }
    }
    closeContextMenu();
}

function renderTabs() {
    tabsContainer.innerHTML = '';
    
    tabs.forEach(tab => {
        const tabEl = document.createElement('div');
        tabEl.className = `tab ${tab.id === activeTabId ? 'active' : ''}`;
        tabEl.dataset.id = tab.id;
        
        tabEl.innerHTML = `
            <div class="tab-icon"><i class="fas ${tab.favicon}"></i></div>
            <div class="tab-title">${tab.title}</div>
            <div class="tab-close" title="Close"><i class="fas fa-times"></i></div>
        `;
        
        // Left click to switch
        tabEl.addEventListener('click', (e) => {
            if (!e.target.closest('.tab-close')) {
                switchTab(tab.id);
            }
        });
        
        // Close button click
        const closeBtn = tabEl.querySelector('.tab-close');
        closeBtn.addEventListener('click', (e) => closeTab(tab.id, e));
        
        // Right click context menu
        tabEl.addEventListener('contextmenu', (e) => {
            e.preventDefault();
            showContextMenu(e.pageX, e.pageY, tab.id);
        });
        
        tabsContainer.appendChild(tabEl);
    });
}

// Navigation Logic
function navigateTab(id, rawUrl) {
    const tab = tabs.find(t => t.id === id);
    if (!tab) return;
    
    let url = rawUrl;
    if (!url.startsWith('http') && !url.startsWith('aether://') && !url.startsWith('file://') && !url.toLowerCase().startsWith('c:\\')) {
        // If it's a domain, prepend https
        if (url.includes('.') && !url.includes(' ')) {
            url = 'https://' + url;
        } else {
            // Otherwise search
            url = `https://duckduckgo.com/?q=${encodeURIComponent(url)}`;
        }
    }
    
    // Update history if this is a new navigation
    if (tab.history[tab.currentIndex] !== url) {
        tab.history = tab.history.slice(0, tab.currentIndex + 1);
        tab.history.push(url);
        tab.currentIndex++;
    }
    
    updateAddressBar(url);
    updateNavButtons(tab);
    
    const iframe = document.getElementById(`iframe-${id}`);
    
    // Simulate navigation process
    tab.title = 'Loading...';
    tab.favicon = 'fa-circle-notch fa-spin';
    renderTabs();
    
    if (isAetherMode) {
        tab.chromiumFallback = false;
        // Increment render generation to cancel any in-flight renders for this tab
        renderGeneration[id] = (renderGeneration[id] || 0) + 1;
        const thisGeneration = renderGeneration[id];
        
        aetherOverlay.classList.add('active');
        setTimeout(() => {
            aetherOverlay.classList.remove('active');
            updateTabMetadata(id, url);
            let displayHost;
            try { displayHost = new URL(url).hostname; } catch { displayHost = url.split('\\').pop() || url; }
            showToast('Aether Engine', `Natively parsed layout for ${displayHost}`, 'fa-bolt');
            renderNativeAether(url, id, thisGeneration);
        }, 500);
    } else {
        document.getElementById('aetherCanvas').style.display = 'none';
        const _svgVp1 = document.getElementById('aetherSvgViewport');
        if (_svgVp1) _svgVp1.style.display = 'none';
        iframe.style.display = 'block';
        iframe.src = url;
        setTimeout(() => {
            updateTabMetadata(id, url);
        }, 800);
    }
}

function goBack() {
    const tab = tabs.find(t => t.id === activeTabId);
    if (tab && tab.currentIndex > 0) {
        tab.currentIndex--;
        const url = tab.history[tab.currentIndex];
        navigateTabSilently(tab.id, url);
    }
}

function goForward() {
    const tab = tabs.find(t => t.id === activeTabId);
    if (tab && tab.currentIndex < tab.history.length - 1) {
        tab.currentIndex++;
        const url = tab.history[tab.currentIndex];
        navigateTabSilently(tab.id, url);
    }
}

function reloadCurrentTab() {
    const tab = tabs.find(t => t.id === activeTabId);
    if (tab) {
        const url = tab.history[tab.currentIndex];
        navigateTabSilently(tab.id, url);
        showToast('Reloading', `Refreshing page...`, 'fa-redo');
    }
}

// Like navigateTab but doesn't alter history
function navigateTabSilently(id, url) {
    const tab = tabs.find(t => t.id === id);
    if (!tab) return;
    
    updateAddressBar(url);
    updateNavButtons(tab);
    
    const iframe = document.getElementById(`iframe-${id}`);
    tab.title = 'Loading...';
    tab.favicon = 'fa-circle-notch fa-spin';
    renderTabs();
    
    if (isAetherMode) {
        tab.chromiumFallback = false;
        // Increment render generation to cancel any in-flight renders for this tab
        renderGeneration[id] = (renderGeneration[id] || 0) + 1;
        const thisGeneration = renderGeneration[id];
        
        aetherOverlay.classList.add('active');
        setTimeout(() => {
            aetherOverlay.classList.remove('active');
            updateTabMetadata(id, url);
            renderNativeAether(url, id, thisGeneration);
        }, 500);
    } else {
        document.getElementById('aetherCanvas').style.display = 'none';
        const _svgVp2 = document.getElementById('aetherSvgViewport');
        if (_svgVp2) _svgVp2.style.display = 'none';
        iframe.style.display = 'block';
        iframe.src = url;
        setTimeout(() => {
            updateTabMetadata(id, url);
        }, 500);
    }
}

function updateTabMetadata(id, url) {
    const tab = tabs.find(t => t.id === id);
    if (!tab) return;
    
    try {
        const urlObj = new URL(url);
        tab.title = urlObj.hostname.replace('www.', '');
        tab.favicon = getFaviconClass(urlObj.hostname);
    } catch (e) {
        // Handle local file paths
        const fileName = url.split('\\').pop() || url.split('/').pop() || 'Local File';
        tab.title = fileName.length > 30 ? fileName.substring(0, 30) + '…' : fileName;
        tab.favicon = 'fa-file-code';
    }
    
    renderTabs();
    checkBookmarkStatus(url);
}

function getFaviconClass(hostname) {
    if (hostname.includes('github')) return 'fa-github';
    if (hostname.includes('youtube')) return 'fa-youtube';
    if (hostname.includes('reddit')) return 'fa-reddit-alien';
    if (hostname.includes('figma')) return 'fa-figma';
    if (hostname.includes('wikipedia')) return 'fa-wikipedia-w';
    if (hostname.includes('google')) return 'fa-google';
    return 'fa-globe';
}

function updateAddressBar(url) {
    if (url.startsWith('https://')) {
        protocolBadge.textContent = 'https://';
        addressInput.value = url.substring(8);
        protocolBadge.style.color = '#4ade80';
    } else if (url.startsWith('http://')) {
        protocolBadge.textContent = 'http://';
        addressInput.value = url.substring(7);
        protocolBadge.style.color = '#ffbd2e';
    } else if (url.startsWith('aether://')) {
        protocolBadge.textContent = 'aether://';
        addressInput.value = url.substring(9);
        protocolBadge.style.color = '#00e5ff';
    } else {
        protocolBadge.textContent = '';
        addressInput.value = url;
    }
    checkBookmarkStatus(url);
}

function updateNavButtons(tab) {
    backBtn.disabled = tab.currentIndex <= 0;
    forwardBtn.disabled = tab.currentIndex >= tab.history.length - 1;
}

// Bookmarks Logic
function renderBookmarks() {
    bookmarksBar.innerHTML = '';
    bookmarks.forEach(bm => {
        const a = document.createElement('a');
        a.href = '#';
        a.className = 'bookmark-item';
        a.innerHTML = `<i class="fab ${bm.icon} fas"></i> ${bm.title}`;
        a.addEventListener('click', (e) => {
            e.preventDefault();
            navigateTab(activeTabId, bm.url);
        });
        bookmarksBar.appendChild(a);
    });
}

function toggleBookmark() {
    const tab = tabs.find(t => t.id === activeTabId);
    if (!tab) return;
    
    const url = tab.history[tab.currentIndex];
    const index = bookmarks.findIndex(b => b.url === url);
    
    if (index !== -1) {
        bookmarks.splice(index, 1);
        bookmarkBtn.classList.remove('bookmarked');
        showToast('Bookmark Removed', 'Page removed from bookmarks', 'fa-info-circle');
    } else {
        bookmarks.push({
            url,
            title: tab.title,
            icon: tab.favicon
        });
        bookmarkBtn.classList.add('bookmarked');
        showToast('Bookmark Added', 'Page added to bookmarks', 'fa-star');
    }
    renderBookmarks();
}

function checkBookmarkStatus(url) {
    const isBookmarked = bookmarks.some(b => b.url === url);
    if (isBookmarked) {
        bookmarkBtn.classList.add('bookmarked');
    } else {
        bookmarkBtn.classList.remove('bookmarked');
    }
}

// Event Listeners
function setupEventListeners() {
    // Window Drag (Tauri v1)
    document.querySelector('.title-bar').addEventListener('mousedown', (e) => {
        // Only drag if clicking on the bar itself, not on buttons/tabs
        if (!e.target.closest('.window-controls') &&
            !e.target.closest('.tabs-container') &&
            !e.target.closest('.new-tab-btn')) {
            appWindow.startDragging();
        }
    });

    // Window Controls (Tauri v1)
    document.querySelector('.control.red').addEventListener('click', () => appWindow.close());
    document.querySelector('.control.yellow').addEventListener('click', () => appWindow.minimize());
    document.querySelector('.control.green').addEventListener('click', async () => {
        const isMaximized = await appWindow.isMaximized();
        isMaximized ? appWindow.unmaximize() : appWindow.maximize();
    });

    newTabBtn.addEventListener('click', () => createNewTab());
    
    addressInput.addEventListener('keypress', (e) => {
        if (e.key === 'Enter') {
            navigateTab(activeTabId, addressInput.value);
            addressInput.blur();
        }
    });
    
    addressInput.addEventListener('focus', function() {
        this.select();
    });

    backBtn.addEventListener('click', goBack);
    forwardBtn.addEventListener('click', goForward);
    reloadBtn.addEventListener('click', reloadCurrentTab);
    homeBtn.addEventListener('click', () => navigateTab(activeTabId, 'https://duckduckgo.com'));
    
    bookmarkBtn.addEventListener('click', toggleBookmark);

    // Engine Toggle Logic
    engineToggle.addEventListener('click', () => {
        isAetherMode = !isAetherMode;
        
        if (isAetherMode) {
            aetherIndicator.classList.add('active');
            chromiumIndicator.classList.remove('active');
            
            renderingModeBadge.textContent = 'Aether Engine';
            renderingModeBadge.className = 'mode-badge aether-mode';
            showToast('Engine Switch', 'Aether Rendering Engine Activated', 'fa-bolt');
            
            reloadCurrentTab();
        } else {
            chromiumIndicator.classList.add('active');
            aetherIndicator.classList.remove('active');
            
            renderingModeBadge.textContent = 'Chromium Fallback';
            renderingModeBadge.className = 'mode-badge chromium-mode';
            showToast('Engine Switch', 'Chromium Fallback Activated', 'fa-chrome');
            
            // Hide the SVG viewport when switching to Chromium
            const _svgHide = document.getElementById('aetherSvgViewport');
            if (_svgHide) _svgHide.style.display = 'none';
            
            const tab = tabs.find(t => t.id === activeTabId);
            if(tab) {
                const url = tab.history[tab.currentIndex];
                const iframe = document.getElementById(`iframe-${tab.id}`);
                iframe.src = url;
            }
        }
    });

    // Panels Logic
    menuBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        settingsPanel.classList.add('open');
        closeAllDropdowns();
    });

    closeSettings.addEventListener('click', () => {
        settingsPanel.classList.remove('open');
    });

    toggleBookmarksBar.addEventListener('change', (e) => {
        if (e.target.checked) {
            bookmarksBar.classList.remove('hidden');
        } else {
            bookmarksBar.classList.add('hidden');
        }
    });
    
    downloadsBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        toggleDropdown(downloadsPanel);
    });
    
    extensionsBtn.addEventListener('click', (e) => {
        e.stopPropagation();
        toggleDropdown(extensionsPanel);
    });
    
    document.addEventListener('click', (e) => {
        if (!settingsPanel.contains(e.target) && e.target !== menuBtn && !menuBtn.contains(e.target)) {
            settingsPanel.classList.remove('open');
        }
        
        if (!downloadsPanel.contains(e.target) && !downloadsBtn.contains(e.target) &&
            !extensionsPanel.contains(e.target) && !extensionsBtn.contains(e.target)) {
            closeAllDropdowns();
        }
        
        closeContextMenu();
    });
    
    // Context Menu Actions
    document.getElementById('ctxNewTab').addEventListener('click', () => createNewTab());
    document.getElementById('ctxReloadTab').addEventListener('click', () => {
        if(contextMenuTargetId) {
            const oldActive = activeTabId;
            switchTab(contextMenuTargetId);
            reloadCurrentTab();
            switchTab(oldActive);
        }
    });
    document.getElementById('ctxDuplicateTab').addEventListener('click', () => {
        if(contextMenuTargetId) {
            const tab = tabs.find(t => t.id === contextMenuTargetId);
            if(tab) createNewTab(tab.history[tab.currentIndex]);
        }
    });
    document.getElementById('ctxCloseTab').addEventListener('click', () => {
        if(contextMenuTargetId) closeTab(contextMenuTargetId);
    });
    document.getElementById('ctxCloseOtherTabs').addEventListener('click', () => {
        if(contextMenuTargetId) {
            const tabsToClose = tabs.filter(t => t.id !== contextMenuTargetId).map(t => t.id);
            tabsToClose.forEach(id => closeTab(id));
        }
    });
}

function toggleDropdown(panel) {
    const isOpen = panel.classList.contains('open');
    closeAllDropdowns();
    if (!isOpen) panel.classList.add('open');
}

function closeAllDropdowns() {
    downloadsPanel.classList.remove('open');
    extensionsPanel.classList.remove('open');
}

// Context Menu Logic
function showContextMenu(x, y, tabId) {
    contextMenuTargetId = tabId;
    tabContextMenu.style.left = `${x}px`;
    tabContextMenu.style.top = `${y}px`;
    tabContextMenu.classList.add('active');
}

function closeContextMenu() {
    tabContextMenu.classList.remove('active');
    setTimeout(() => { contextMenuTargetId = null; }, 200);
}

// Toast Notifications
function showToast(title, message, iconClass) {
    const toast = document.createElement('div');
    toast.className = 'toast';
    toast.innerHTML = `
        <div class="toast-icon"><i class="fas ${iconClass}"></i></div>
        <div class="toast-content">
            <div class="toast-title">${title}</div>
            <div class="toast-message">${message}</div>
        </div>
    `;
    
    notificationsContainer.appendChild(toast);
    
    setTimeout(() => {
        toast.classList.add('fade-out');
        setTimeout(() => toast.remove(), 400);
    }, 4000);
}

// Native Render Integration
async function renderNativeAether(url, tabId, generation) {
    // Hide canvas (no longer used) and all iframes
    document.getElementById('aetherCanvas').style.display = 'none';
    document.querySelectorAll('.viewport-container iframe').forEach(frame => {
        frame.style.display = 'none';
    });

    // Reuse or create the SVG viewport div
    let svgViewport = document.getElementById('aetherSvgViewport');
    if (!svgViewport) {
        svgViewport = document.createElement('div');
        svgViewport.id = 'aetherSvgViewport';
        svgViewport.style.cssText = 'position:absolute;top:0;left:0;width:100%;height:100%;overflow:auto;background:#fff;z-index:10;';
        svgViewport.addEventListener('click', (event) => {
            const link = event.target.closest('a[href]');
            if (!link) return;
            event.preventDefault();
            navigateTab(activeTabId, link.getAttribute('href'));
        });
        viewportContainer.appendChild(svgViewport);
    }

    svgViewport.style.display = 'block';
    svgViewport.innerHTML = '<div style="display:flex;align-items:center;justify-content:center;height:100%;color:#888;font-family:sans-serif;font-size:14px;">Rendering…</div>';

    // Helper: invoke with a JS-side timeout so we never hang forever
    function invokeWithTimeout(cmd, args, timeoutMs) {
        return Promise.race([
            invoke(cmd, args),
            new Promise((_, reject) =>
                setTimeout(() => reject(new Error('Render timed out on the frontend')), timeoutMs)
            )
        ]);
    }

    // Retry up to 2 times if the backend says "still rendering" (rapid navigation)
    const maxRetries = 2;
    for (let attempt = 0; attempt <= maxRetries; attempt++) {
        // Bail if this render is already stale
        if (renderGeneration[tabId] !== generation) {
            console.log('[Aether] Discarding stale render for', url);
            return;
        }

        try {
            const viewportWidth = Math.max(320, Math.round(svgViewport.clientWidth || viewportContainer.clientWidth || 800));
            const viewportHeight = Math.max(240, Math.round(svgViewport.clientHeight || viewportContainer.clientHeight || 600));
            const prefersDark = window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? false;
            const svgString = await invokeWithTimeout('render_page_to_svg', { url, viewportWidth, viewportHeight, prefersDark }, 20000);
            
            // Guard: check if this render is still valid
            if (renderGeneration[tabId] !== generation) {
                console.log('[Aether] Discarding stale render for', url);
                return;
            }
            
            console.log('[Aether] SVG received, length:', svgString.length);
            
            // Store the SVG content in the tab for later restoration
            const tab = tabs.find(t => t.id === tabId);
            if (tab) {
                tab.svgContent = svgString;
                tab.renderedUrl = url;
            }
            
            // Only apply to the viewport if this tab is still the active one
            if (activeTabId === tabId) {
                svgViewport.innerHTML = svgString;
                
                const svgEl = svgViewport.querySelector('svg');
                if (svgEl) {
                    svgEl.style.width = '100%';
                    svgEl.style.height = 'auto';
                    svgEl.style.display = 'block';
                }
            }
            return; // Success — exit the retry loop
        } catch (e) {
            const errStr = e.toString();
            const isInProgress = errStr.includes('still rendering');
            if (isInProgress && attempt < maxRetries) {
                console.log(`[Aether] Render busy, retrying in 1s (attempt ${attempt + 1}/${maxRetries})...`);
                await new Promise(r => setTimeout(r, 1000));
                continue; // Retry
            }
            
            console.error('Native Render Error:', e);
            
            // Only show error if this render is still valid
            if (renderGeneration[tabId] === generation && activeTabId === tabId) {
                svgViewport.innerHTML = '<div style="padding:2rem;font-family:sans-serif;color:#c00"><strong>Render Error</strong><br>' + errStr + '</div>';
                showToast('Render Error', 'Failed to render natively: ' + errStr, 'fa-times-circle');
            }
            return;
        }
    }
}

// Start
init();
