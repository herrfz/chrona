import { useEffect, useMemo, useState } from 'react'
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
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

  const refresh = async () => {
    const [nextSources, nextAssets] = await Promise.all([
      invoke<Source[]>('list_sources'),
      invoke<Asset[]>('list_assets', { limit: 500, offset: 0 }),
    ])
    setSources(nextSources)
    setAssets(nextAssets)
    setSourcesById(Object.fromEntries(nextSources.map((source) => [source.id, source])))
  }

  useEffect(() => {
    void refresh()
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
    await invoke<number>('scan_source', { id })
    await refresh()
  }

  const mediaUrl = (asset: Asset) => {
    const source = sourcesById[asset.source_id]
    if (!source) return ''
    const absolutePath = `${source.root_path}/${asset.relative_path}`
    return convertFileSrc(absolutePath)
  }

  const dateLabel = (asset: Asset) =>
    asset.capture_date ? asset.capture_date.slice(0, 10) : 'Unknown date'

  const groupedAssets = useMemo(() => {
    const visibleAssets =
      section === 'Library'
        ? assets
        : sources.some((source) => source.name === section)
          ? assets.filter((asset) => sourcesById[asset.source_id]?.name === section)
          : []
    if (viewMode === 'Years') {
      return visibleAssets.reduce<Record<string, Asset[]>>((groups, asset) => {
        const year = asset.capture_date?.slice(0, 4) || 'Unknown'
        ;(groups[year] ||= []).push(asset)
        return groups
      }, {})
    }
    return visibleAssets.reduce<Record<string, Asset[]>>((groups, asset) => {
      const month = asset.capture_date?.slice(0, 7) || 'Unknown'
      ;(groups[month] ||= []).push(asset)
      return groups
    }, {})
  }, [assets, viewMode, section, sources, sourcesById])

  const navigateMedia = (direction: number) => {
    if (!selected) return
    const index = assets.findIndex((asset) => asset.id === selected.id)
    const next = assets[index + direction]
    if (next) setSelected(next)
  }

  useEffect(() => {
    if (!selected) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setSelected(null)
      if (event.key === 'ArrowLeft') navigateMedia(-1)
      if (event.key === 'ArrowRight') navigateMedia(1)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [selected, assets])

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
            <span className="asset-count">{assets.length} items</span>
          </div>
          <div className="toolbar-actions">
            <button className="icon-button" title="Search"><Search size={17} /></button>
            <button className="icon-button" title="Add source" onClick={addSource}><Plus size={18} /></button>
          </div>
        </header>

        {section === 'Library' && (
          <>
            <div className="gallery-toolbar">
              <div className="segmented">
                {(['All', 'Months', 'Years'] as ViewMode[]).map((mode) => (
                  <button key={mode} className={viewMode === mode ? 'active' : ''} onClick={() => setViewMode(mode)}>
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
              <div className="gallery-scroll">
                {Object.entries(groupedAssets).map(([group, items]) => (
                  <section className="gallery-section" key={group}>
                    {viewMode !== 'All' && <h2>{group}</h2>}
                    <div className="gallery-grid" style={{ gridTemplateColumns: `repeat(auto-fill, minmax(${thumbnailSize}px, 1fr))` }}>
                      {items.map((asset) => (
                        <button
                          className="media-tile"
                          key={asset.id}
                          onDoubleClick={() => setSelected(asset)}
                          onClick={() => setSelected(asset)}
                          title={`${asset.file_name} · ${dateLabel(asset)}`}
                        >
                          {asset.media_type === 'video' ? (
                            <video src={mediaUrl(asset)} muted preload="metadata" />
                          ) : (
                            <img src={mediaUrl(asset)} alt={asset.file_name} loading="lazy" />
                          )}
                          {asset.media_type === 'video' && <span className="video-badge"><Video size={12} /> Video</span>}
                        </button>
                      ))}
                    </div>
                  </section>
                ))}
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
            <button className="icon-button" onClick={() => setSelected(null)}><X size={18} /></button>
            <div>
              <strong>{selected.file_name}</strong>
              <span>{dateLabel(selected)}</span>
            </div>
          </div>
          <button className="viewer-arrow left" onClick={() => navigateMedia(-1)}><ChevronLeft size={26} /></button>
          <div className="viewer-media">
            {selected.media_type === 'video' ? (
              <video src={mediaUrl(selected)} controls autoPlay muted />
            ) : (
              <img src={mediaUrl(selected)} alt={selected.file_name} />
            )}
          </div>
          <button className="viewer-arrow right" onClick={() => navigateMedia(1)}><ChevronRight size={26} /></button>
        </div>
      )}
    </div>
  )
}

export default App
