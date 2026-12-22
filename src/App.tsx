import { useEffect, useMemo, useRef, useState } from 'react'
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import { revealItemInDir } from '@tauri-apps/plugin-opener'
import { useVirtualizer } from '@tanstack/react-virtual'
import {
  Image as ImageIcon,
  Import,
  Library,
  Plus,
  Search,
  Settings,
  SlidersHorizontal,
  Trash2,
  Video,
  ChevronLeft,
  ChevronRight,
  X,
  ScanLine,
  Info,
  Maximize,
  ZoomIn,
  ZoomOut,
  FolderOpen,
} from 'lucide-react'
import './App.css'

type Source = {
  id: number
  name: string
  root_path: string
  enabled: boolean
  availability: string
}

type Asset = {
  id: number
  source_id: number
  relative_path: string
  file_name: string
  extension: string
  media_type: string
  file_size: number
  modified_at: number
  capture_date: string | null
  capture_date_source: string | null
  width: number | null
  height: number | null
  duration_ms: number | null
  thumbnail_cache_ref: string | null
  availability: string
}

type ViewMode = 'All' | 'Months' | 'Years'

function App() {
  const [sources, setSources] = useState<Source[]>([])
  const [assets, setAssets] = useState<Asset[]>([])
  const [viewMode, setViewMode] = useState<ViewMode>('All')
  const [section, setSection] = useState('Library')
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false)
  const [selected, setSelected] = useState<Asset | null>(null)
  const [thumbnailSize, setThumbnailSize] = useState(176)
  const [sourcesById, setSourcesById] = useState<Record<number, Source>>({})
  const [scanProgress, setScanProgress] = useState<{ processed: number; discovered: number } | null>(null)
  const [assetTotal, setAssetTotal] = useState(0)
  const [visibleDate, setVisibleDate] = useState('')
  const galleryRef = useRef<HTMLDivElement>(null)
  const galleryScrollTop = useRef(0)
  const [galleryWidth, setGalleryWidth] = useState(1000)
  const [selectedYear, setSelectedYear] = useState<string | null>(null)
  const [zoom, setZoom] = useState(1)
  const [zoomMode, setZoomMode] = useState<'fit' | 'actual'>('fit')
  const [metadataOpen, setMetadataOpen] = useState(false)
  const [pan, setPan] = useState({ x: 0, y: 0 })
  const [dragStart, setDragStart] = useState<{ x: number; y: number } | null>(null)

  const refresh = async () => {
    const [nextSources, nextAssets, total] = await Promise.all([
      invoke<Source[]>('list_sources'),
      invoke<Asset[]>('list_assets', { limit: 500, offset: 0 }),
      invoke<number>('count_assets'),
    ])
    setSources(nextSources)
    setAssets(nextAssets)
    setAssetTotal(total)
    setSourcesById(Object.fromEntries(nextSources.map((source) => [source.id, source])))
  }

  useEffect(() => {
    void refresh()
    let unlisten: (() => void) | undefined
    void listen<{ processed: number; discovered: number; canceled: boolean }>('scan-progress', (event) => {
      setScanProgress({ processed: event.payload.processed, discovered: event.payload.discovered })
      if (event.payload.processed >= event.payload.discovered || event.payload.canceled) {
        window.setTimeout(() => setScanProgress(null), 500)
      }
    }).then((stop) => { unlisten = stop })
    return () => unlisten?.()
  }, [])

  const addSource = async () => {
    const selectedFolder = await open({ directory: true, multiple: false })
    if (!selectedFolder) return
    const rootPath = Array.isArray(selectedFolder) ? selectedFolder[0] : selectedFolder
    const name = rootPath.split(/[\\/]/).filter(Boolean).pop() || 'Photo Library'
    await invoke('add_source', { name, rootPath })
    await refresh()
  }

  const removeSource = async (id: number) => {
    await invoke('remove_source', { id })
    await refresh()
  }

  const scanSource = async (id: number) => {
    setScanProgress({ processed: 0, discovered: 0 })
    await invoke<number>('scan_source', { id })
    await refresh()
  }

  const cancelScan = async () => {
    await invoke('cancel_scan')
  }

  const mediaUrl = (asset: Asset) => {
    const source = sourcesById[asset.source_id]
    if (!source) return ''
    const absolutePath = `${source.root_path}/${asset.relative_path}`
    return convertFileSrc(absolutePath)
  }

  const thumbnailUrl = (asset: Asset) =>
    asset.thumbnail_cache_ref ? convertFileSrc(asset.thumbnail_cache_ref) : mediaUrl(asset)

  const dateLabel = (asset: Asset) =>
    asset.capture_date ? asset.capture_date.slice(0, 10) : 'Unknown date'

  const formatDate = (value: string) => {
    const date = new Date(`${value}T12:00:00`)
    return Number.isNaN(date.getTime())
      ? value
      : new Intl.DateTimeFormat(undefined, { month: 'long', day: 'numeric', year: 'numeric' }).format(date)
  }

  const formatMonth = (value: string) => {
    if (value === 'Unknown') return 'Unknown date'
    const date = new Date(`${value}-01T12:00:00`)
    return Number.isNaN(date.getTime())
      ? value
      : new Intl.DateTimeFormat(undefined, { month: 'long', year: 'numeric' }).format(date)
  }

  const visibleAssets = useMemo(() => {
    let filtered = assets
    if (sources.some((source) => source.name === section)) {
      filtered = assets.filter((asset) => sourcesById[asset.source_id]?.name === section)
    } else if (section !== 'Library') {
      return []
    }
    if (viewMode === 'Months' && selectedYear) {
      filtered = filtered.filter((asset) => asset.capture_date?.startsWith(selectedYear))
    }
    return filtered
  }, [assets, section, sources, sourcesById, viewMode, selectedYear])

  const groupedAssets = useMemo(() => {
    if (viewMode === 'Years') {
      return visibleAssets.reduce<Record<string, Asset[]>>((groups, asset) => {
        const year = asset.capture_date?.slice(0, 4) || 'Unknown'
        ;(groups[year] ||= []).push(asset)
        return groups
      }, {})
    }
    if (viewMode === 'All') {
      return visibleAssets.reduce<Record<string, Asset[]>>((groups, asset) => {
        const date = asset.capture_date?.slice(0, 10) || 'Unknown'
        ;(groups[date] ||= []).push(asset)
        return groups
      }, {})
    }
    return visibleAssets.reduce<Record<string, Asset[]>>((groups, asset) => {
      const month = asset.capture_date?.slice(0, 7) || 'Unknown'
      ;(groups[month] ||= []).push(asset)
      return groups
    }, {})
  }, [visibleAssets, viewMode])

  const loadMore = async () => {
    if (assets.length >= assetTotal) return
    const next = await invoke<Asset[]>('list_assets', {
      limit: 500,
      offset: assets.length,
    })
    setAssets((current) => [...current, ...next.filter((item) => !current.some((existing) => existing.id === item.id))])
  }

  const columnCount = Math.max(2, Math.floor((galleryWidth - 16) / (thumbnailSize + 3)))
  const virtualRows = useMemo(() => {
    if (viewMode === 'Years') {
      return Object.entries(groupedAssets).map(([year, items]) => ({
        key: year,
        label: year,
        items,
        kind: 'year' as const,
      }))
    }
    return Object.entries(groupedAssets).map(([group, items]) => ({
      key: group,
      label: viewMode === 'All'
        ? (group === 'Unknown' ? 'Unknown date' : formatDate(group))
        : formatMonth(group),
      items,
      kind: 'media' as const,
    }))
  }, [groupedAssets, viewMode])

  const rowHeight = (row: (typeof virtualRows)[number]) => {
    if (row.kind === 'year') return 226
    const gridRows = Math.max(1, Math.ceil(row.items.length / columnCount))
    return 42 + gridRows * (thumbnailSize + 3)
  }

  const rowVirtualizer = useVirtualizer({
    count: virtualRows.length,
    getScrollElement: () => galleryRef.current,
    estimateSize: (index) => rowHeight(virtualRows[index]),
    overscan: 3,
  })

  useEffect(() => {
    const element = galleryRef.current
    if (!element) return
    const updateWidth = () => setGalleryWidth(element.clientWidth)
    updateWidth()
    const observer = new ResizeObserver(updateWidth)
    observer.observe(element)
    return () => observer.disconnect()
  }, [section, viewMode])

  useEffect(() => {
    const items = rowVirtualizer.getVirtualItems()
    const first = items[0]
    if (first) setVisibleDate(virtualRows[first.index]?.label || '')
  }, [rowVirtualizer, virtualRows])

  useEffect(() => {
    const element = galleryRef.current
    if (!element) return
    const handleScroll = () => {
      galleryScrollTop.current = element.scrollTop
      if (element.scrollHeight - element.scrollTop - element.clientHeight < 600) {
        void loadMore()
      }
    }
    element.addEventListener('scroll', handleScroll, { passive: true })
    return () => element.removeEventListener('scroll', handleScroll)
  }, [assets.length, assetTotal])

  const navigateMedia = (direction: number) => {
    if (!selected) return
    const index = assets.findIndex((asset) => asset.id === selected.id)
    const next = assets[index + direction]
    if (next) {
      setSelected(next)
      setZoom(1)
      setPan({ x: 0, y: 0 })
    }
  }

  const openMedia = (asset: Asset) => {
    if (galleryRef.current) galleryScrollTop.current = galleryRef.current.scrollTop
    setSelected(asset)
    setZoom(1)
    setZoomMode('fit')
    setPan({ x: 0, y: 0 })
  }

  const closeMedia = () => {
    setSelected(null)
    setMetadataOpen(false)
    window.requestAnimationFrame(() => {
      if (galleryRef.current) galleryRef.current.scrollTop = galleryScrollTop.current
    })
  }

  useEffect(() => {
    if (!selected) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') closeMedia()
      if (event.key === 'ArrowLeft') navigateMedia(-1)
      if (event.key === 'ArrowRight') navigateMedia(1)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [selected, assets])

  useEffect(() => {
    if (!selected) return
    const index = assets.findIndex((asset) => asset.id === selected.id)
    ;[-1, 1].forEach((direction) => {
      const asset = assets[index + direction]
      if (asset?.media_type === 'image') {
        const image = new Image()
        image.src = mediaUrl(asset)
      }
    })
  }, [selected, assets, sourcesById])

  const revealOriginal = async () => {
    if (!selected) return
    const source = sourcesById[selected.source_id]
    if (!source) return
    await revealItemInDir(`${source.root_path}/${selected.relative_path}`)
  }

  const toggleFullscreen = async () => {
    if (document.fullscreenElement) {
      await document.exitFullscreen()
    } else {
      await document.documentElement.requestFullscreen()
    }
  }

  const formatFileSize = (bytes: number) => {
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  }

  const formatDuration = (duration: number | null) => {
    if (!duration) return null
    const totalSeconds = Math.round(duration / 1000)
    const minutes = Math.floor(totalSeconds / 60)
    const seconds = totalSeconds % 60
    return `${minutes}:${seconds.toString().padStart(2, '0')}`
  }

  return (
    <div className={`app-shell ${sidebarCollapsed ? 'sidebar-collapsed' : ''}`}>
      <aside className="sidebar">
        <div className="brand">
          <span className="brand-mark"><Library size={16} /></span>
          {!sidebarCollapsed && <strong>Chrona</strong>}
        </div>
        <nav>
          <div className="nav-label">{sidebarCollapsed ? '' : 'Library'}</div>
          <button className={section === 'Library' ? 'active' : ''} onClick={() => setSection('Library')}>
            <ImageIcon size={18} /><span>All Photos</span>
          </button>
          {sources.map((source) => (
            <button key={source.id} className={section === source.name ? 'active' : ''} onClick={() => setSection(source.name)}>
              <span className={`source-dot ${source.availability}`} />
              <span>{source.name}</span>
            </button>
          ))}
          <div className="nav-label">{sidebarCollapsed ? '' : 'Tools'}</div>
          <button className={section === 'Import' ? 'active' : ''} onClick={() => setSection('Import')}>
            <Import size={18} /><span>Import</span>
          </button>
          <button className={section === 'Settings' ? 'active' : ''} onClick={() => setSection('Settings')}>
            <Settings size={18} /><span>Settings</span>
          </button>
        </nav>
        <button className="collapse-button" onClick={() => setSidebarCollapsed((value) => !value)}>
          <ChevronLeft size={16} />
        </button>
      </aside>

      <main>
        <header className="topbar">
          <div>
            <h1>{section}</h1>
            <span className="asset-count">{assetTotal || assets.length} items</span>
          </div>
          <div className="toolbar-actions">
            <button className="icon-button" title="Search"><Search size={17} /></button>
            <button className="icon-button" title="Add source" onClick={addSource}><Plus size={18} /></button>
          </div>
        </header>

        {scanProgress && (
          <div className="scan-progress">
            <div>
              <span>Scanning library</span>
              <strong>{scanProgress.processed} / {scanProgress.discovered}</strong>
            </div>
            <progress
              max={Math.max(scanProgress.discovered, 1)}
              value={scanProgress.processed}
            />
            <button onClick={cancelScan}>Cancel</button>
          </div>
        )}

        {section === 'Library' && (
          <>
            <div className="gallery-toolbar">
              <div className="segmented">
                {(['All', 'Months', 'Years'] as ViewMode[]).map((mode) => (
                  <button key={mode} className={viewMode === mode ? 'active' : ''} onClick={() => {
                    setSelectedYear(null)
                    setViewMode(mode)
                  }}>
                    {mode}
                  </button>
                ))}
              </div>
              <button className="icon-button" title="Thumbnail size">
                <SlidersHorizontal size={16} />
              </button>
              <input
                aria-label="Thumbnail size"
                type="range"
                min="120"
                max="260"
                value={thumbnailSize}
                onChange={(event) => setThumbnailSize(Number(event.target.value))}
              />
            </div>

            {assets.length === 0 ? (
              <div className="empty-state">
                <div className="empty-icon"><Library size={30} /></div>
                <h2>Your library is empty</h2>
                <p>Add a folder to begin indexing photos and videos.</p>
                <button className="primary-button" onClick={addSource}><Plus size={16} /> Add Source</button>
              </div>
            ) : (
              <div className="gallery-scroll" ref={galleryRef}>
                {viewMode === 'All' && visibleDate && (
                  <div className="date-overlay">{visibleDate}</div>
                )}
                <div
                  className="virtual-gallery"
                  style={{ height: rowVirtualizer.getTotalSize(), position: 'relative' }}
                >
                  {rowVirtualizer.getVirtualItems().map((virtualRow) => {
                    const row = virtualRows[virtualRow.index]
                    return (
                      <section
                        className={row.kind === 'year' ? 'year-row' : 'gallery-section'}
                        key={row.key}
                        style={{
                          position: 'absolute',
                          top: 0,
                          left: 0,
                          width: '100%',
                          transform: `translateY(${virtualRow.start}px)`,
                        }}
                      >
                        {row.kind === 'year' ? (
                          <button
                            className="year-card"
                            onClick={() => {
                              setSelectedYear(row.label)
                              setViewMode('Months')
                              window.requestAnimationFrame(() => galleryRef.current?.scrollTo({ top: 0 }))
                            }}
                            title={`Open ${row.label}`}
                          >
                            {row.items[0] && (
                              <img src={thumbnailUrl(row.items[0])} alt="" loading="lazy" />
                            )}
                            <span>{row.label}</span>
                            <small>{row.items.length} items</small>
                          </button>
                        ) : (
                          <>
                            {viewMode !== 'All' && <h2>{row.label}</h2>}
                            <div
                              className="gallery-grid"
                              style={{
                                gridTemplateColumns: `repeat(${columnCount}, minmax(0, 1fr))`,
                              }}
                            >
                              {row.items.map((asset) => (
                                <button
                                  className="media-tile"
                                  key={asset.id}
                                  onDoubleClick={() => openMedia(asset)}
                                  onClick={() => openMedia(asset)}
                                  title={`${asset.file_name} · ${dateLabel(asset)}`}
                                >
                                  <img src={thumbnailUrl(asset)} alt={asset.file_name} loading="lazy" />
                                  {asset.media_type === 'video' && (
                                    <span className="video-badge">
                                      <Video size={12} />
                                      {formatDuration(asset.duration_ms) || 'Video'}
                                    </span>
                                  )}
                                </button>
                              ))}
                            </div>
                          </>
                        )}
                      </section>
                    )
                  })}
                </div>
              </div>
            )}
          </>
        )}

        {section === 'Import' && (
          <div className="panel">
            <h2>Import</h2>
            <p>Preview and copy media into configured destinations.</p>
            <button className="primary-button" onClick={addSource}><Import size={16} /> Choose source folder</button>
          </div>
        )}

        {section === 'Settings' && (
          <div className="panel settings-panel">
            <h2>Library sources</h2>
            {sources.length === 0 && <p>No source folders configured.</p>}
            {sources.map((source) => (
              <div className="source-row" key={source.id}>
                <div>
                  <strong>{source.name}</strong>
                  <span>{source.root_path}</span>
                </div>
                <div className="source-actions">
                  <button className="icon-button" title="Scan" onClick={() => void scanSource(source.id)}><ScanLine size={16} /></button>
                  <button className="icon-button danger" title="Remove" onClick={() => void removeSource(source.id)}><Trash2 size={16} /></button>
                </div>
              </div>
            ))}
            <button className="primary-button" onClick={addSource}><Plus size={16} /> Add source folder</button>
          </div>
        )}
      </main>

      {selected && (
        <div className="viewer" role="dialog" aria-modal="true">
          <div className="viewer-topbar">
            <button className="icon-button" onClick={closeMedia}><X size={18} /></button>
            <div>
              <strong>{selected.file_name}</strong>
              <span>{dateLabel(selected)}</span>
            </div>
            <div className="viewer-controls">
              {selected.media_type === 'image' && (
                <>
                  <button
                    className="icon-button"
                    title="Zoom out"
                    onClick={() => setZoom((value) => Math.max(0.5, value - 0.25))}
                  >
                    <ZoomOut size={17} />
                  </button>
                  <button
                    className="icon-button"
                    title={zoomMode === 'fit' ? 'Actual size' : 'Fit to window'}
                    onClick={() => {
                      if (zoomMode === 'fit') {
                        setZoomMode('actual')
                        setZoom(1)
                      } else {
                        setZoomMode('fit')
                        setZoom(1)
                      }
                      setPan({ x: 0, y: 0 })
                    }}
                  >
                    <ZoomIn size={17} />
                  </button>
                  <button
                    className="icon-button"
                    title="Zoom in"
                    onClick={() => setZoom((value) => Math.min(6, value + 0.25))}
                  >
                    <ZoomIn size={17} />
                  </button>
                </>
              )}
              <button className="icon-button" title="Reveal in Finder or Explorer" onClick={() => void revealOriginal()}>
                <FolderOpen size={17} />
              </button>
              <button className="icon-button" title="Metadata" onClick={() => setMetadataOpen((value) => !value)}>
                <Info size={17} />
              </button>
              <button className="icon-button" title="Full screen" onClick={() => void toggleFullscreen()}>
                <Maximize size={17} />
              </button>
            </div>
          </div>
          <button className="viewer-arrow left" onClick={() => navigateMedia(-1)}><ChevronLeft size={26} /></button>
          <div className="viewer-media">
            {selected.media_type === 'video' ? (
              <video src={mediaUrl(selected)} controls autoPlay muted />
            ) : (
              <div
                className={`viewer-image-stage ${zoomMode} ${zoom > 1 ? 'can-pan' : ''}`}
                onWheel={(event) => {
                  event.preventDefault()
                  setZoom((value) => Math.min(6, Math.max(0.5, value + (event.deltaY < 0 ? 0.25 : -0.25))))
                }}
                onPointerDown={(event) => {
                  if (zoom <= 1) return
                  setDragStart({ x: event.clientX - pan.x, y: event.clientY - pan.y })
                  event.currentTarget.setPointerCapture(event.pointerId)
                }}
                onPointerMove={(event) => {
                  if (!dragStart) return
                  setPan({ x: event.clientX - dragStart.x, y: event.clientY - dragStart.y })
                }}
                onPointerUp={() => setDragStart(null)}
                onPointerCancel={() => setDragStart(null)}
              >
                {sourcesById[selected.source_id]?.availability === 'offline' ? (
                  <div className="offline-preview">
                    <img
                      src={thumbnailUrl(selected)}
                      alt={selected.file_name}
                      style={{ transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})` }}
                    />
                    <span>Source offline · showing cached preview</span>
                  </div>
                ) : (
                  <img
                    src={mediaUrl(selected)}
                    alt={selected.file_name}
                    style={{ transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})` }}
                  />
                )}
              </div>
            )}
          </div>
          <button className="viewer-arrow right" onClick={() => navigateMedia(1)}><ChevronRight size={26} /></button>
          {metadataOpen && (
            <aside className="metadata-panel">
              <div className="metadata-heading">
                <h2>Info</h2>
                <button className="icon-button" onClick={() => setMetadataOpen(false)}><X size={15} /></button>
              </div>
              <dl>
                <dt>File</dt><dd>{selected.file_name}</dd>
                <dt>Type</dt><dd>{selected.extension.toUpperCase()}</dd>
                <dt>Size</dt><dd>{formatFileSize(selected.file_size)}</dd>
                <dt>Dimensions</dt><dd>{selected.width && selected.height ? `${selected.width} × ${selected.height}` : 'Unknown'}</dd>
                <dt>Capture date</dt><dd>{selected.capture_date || 'Unknown'}</dd>
                <dt>Date source</dt><dd>{selected.capture_date_source || 'Unknown'}</dd>
                {selected.duration_ms && (
                  <><dt>Duration</dt><dd>{formatDuration(selected.duration_ms)}</dd></>
                )}
                <dt>Availability</dt><dd>{sourcesById[selected.source_id]?.availability || selected.availability}</dd>
              </dl>
            </aside>
          )}
        </div>
      )}
    </div>
  )
}

export default App
