(() => {
  const STORAGE_KEY = 'racktop-site-lang'

  const SHOWCASE = [
    {
      id: 'fleet',
      img: 'assets/readme/fleet-overview.png',
      zhLabel: '全局算力总览',
      enLabel: 'Fleet Overview',
      zhCaption: '多台 Linux GPU 服务器在线状态、GPU 显存、温度与 CPU/内存一眼尽览。',
      enCaption: 'Monitor GPU utilization, VRAM, temperature, CPU, and online health across your entire Linux fleet.',
    },
    {
      id: 'idle',
      img: 'assets/readme/idle-compute.png',
      zhLabel: '空闲算力发现',
      enLabel: 'Idle Compute',
      zhCaption: '按显存、利用率、他人占用与持续空闲时间瞬间锁定最优显卡并一键启动。',
      enCaption: 'Filter GPUs by free VRAM, utilization, occupancy, and idle duration to launch in one click.',
    },
    {
      id: 'heatmap',
      img: 'assets/readme/history-heatmap.png',
      zhLabel: '资源历史热力图',
      enLabel: 'History Heatmap',
      zhCaption: '90 天本地与远端历史热力图，精准定位集群峰谷与异常抖动。',
      enCaption: '90-day local and remote history heatmaps expose peak windows and anomalous stalls at a glance.',
    },
    {
      id: 'sync',
      img: 'assets/readme/sync-dialog.png',
      zhLabel: '项目与资产同步',
      enLabel: 'Project Sync',
      zhCaption: '统一管理项目代码、数据集与模型副本，跨服务器一键核验与同步。',
      enCaption: 'Keep project repositories, datasets, and model checkpoints synchronized across servers.',
    },
    {
      id: 'launch',
      img: 'assets/readme/launch-task.png',
      zhLabel: '受管任务启动',
      enLabel: 'Managed Runs',
      zhCaption: '一键选用项目已分配显卡，自动解析 CUDA_VISIBLE_DEVICES 与受管日志路径。',
      enCaption: 'Pick project-allocated GPUs in one click with automatic CUDA_VISIBLE_DEVICES and managed logs.',
    },
    {
      id: 'terminal',
      img: 'assets/readme/terminal.png',
      zhLabel: '内置远程终端',
      enLabel: 'SSH Terminal',
      zhCaption: '复用已验证的 SSH 路由直开终端，支持 ProxyJump 多跳与 Host Key 核验。',
      enCaption: 'Reuse verified SSH routes and multi-hop ProxyJump connections inside a fast native terminal.',
    },
  ]

  function detectInitialLang() {
    const params = new URLSearchParams(window.location.search)
    const queryLang = params.get('lang')
    if (queryLang === 'en' || queryLang === 'zh') return queryLang
    try {
      const saved = window.localStorage.getItem(STORAGE_KEY)
      if (saved === 'en' || saved === 'zh') return saved
    } catch (_) {}
    return navigator.language && navigator.language.toLowerCase().startsWith('zh') ? 'zh' : 'zh'
  }

  let currentLang = detectInitialLang()
  let activeShot = SHOWCASE[0].id

  function applyLang(lang) {
    currentLang = lang
    document.documentElement.lang = lang === 'en' ? 'en' : 'zh-CN'
    document.title = lang === 'en'
      ? 'RackTop — GPU Fleet & AI Agent Orchestration Workspace'
      : 'RackTop — GPU 服务器与 AI Agent 统一调度工作台'

    document.querySelectorAll('[data-zh][data-en]').forEach((el) => {
      const text = el.getAttribute(lang === 'en' ? 'data-en' : 'data-zh')
      if (text !== null) el.textContent = text
    })

    const toggleBtn = document.getElementById('lang-toggle')
    if (toggleBtn) {
      toggleBtn.textContent = lang === 'en' ? '简体中文' : 'English'
      toggleBtn.setAttribute('aria-label', lang === 'en' ? 'Switch to Chinese' : 'Switch to English')
    }

    renderShowcase()

    try {
      window.localStorage.setItem(STORAGE_KEY, lang)
    } catch (_) {}
  }

  function renderShowcase() {
    const tabsEl = document.getElementById('showcase-tabs')
    const imgEl = document.getElementById('showcase-img')
    const captionEl = document.getElementById('showcase-caption')
    if (!tabsEl || !imgEl || !captionEl) return

    tabsEl.innerHTML = ''
    SHOWCASE.forEach((item) => {
      const btn = document.createElement('button')
      btn.type = 'button'
      btn.className = `showcase-tab${item.id === activeShot ? ' is-active' : ''}`
      btn.textContent = currentLang === 'en' ? item.enLabel : item.zhLabel
      btn.addEventListener('click', () => {
        activeShot = item.id
        renderShowcase()
      })
      tabsEl.appendChild(btn)
    })

    const active = SHOWCASE.find((s) => s.id === activeShot) || SHOWCASE[0]
    imgEl.src = active.img
    imgEl.alt = currentLang === 'en' ? active.enLabel : active.zhLabel
    captionEl.textContent = currentLang === 'en' ? active.enCaption : active.zhCaption
  }

  document.addEventListener('DOMContentLoaded', () => {
    const toggleBtn = document.getElementById('lang-toggle')
    if (toggleBtn) {
      toggleBtn.addEventListener('click', () => {
        applyLang(currentLang === 'en' ? 'zh' : 'en')
      })
    }

    applyLang(currentLang)

    if ('IntersectionObserver' in window) {
      const io = new IntersectionObserver(
        (entries) => {
          entries.forEach((entry) => {
            if (entry.isIntersecting) {
              entry.target.classList.add('is-visible')
              io.unobserve(entry.target)
            }
          })
        },
        { threshold: 0.12 }
      )
      document.querySelectorAll('.reveal').forEach((node) => io.observe(node))
    } else {
      document.querySelectorAll('.reveal').forEach((node) => node.classList.add('is-visible'))
    }
  })
})()
