import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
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
  Play,
} from 'lucide-react'
import './App.css'

type Source = {
  id: number
  name: string
  root_path: string
  volume_id: string | null
  enabled: boolean
  availability: string
}

type ScanOutcome = {
  processed: number
  complete: boolean
  canceled: boolean
  inaccessible_entries: number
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
  live_video_relative: string | null
  live_photo_hidden: boolean
  availability: string
}

type ImportDestination = {
  id: number
  name: string
  root_path: string
  folder_template: string
  duplicate_policy: string
  missing_date_policy: string
}

type ImportFile = {
  source_relative_path: string
  destination_relative_path: string
  file_size: number
  content_hash: string
  duplicate: boolean
}

type ImportItem = {
  id: string
  file_name: string
  media_type: string
  capture_date: string
  capture_date_source: string
  uncertain_date: boolean
  live_photo: boolean
  status: string
  files: ImportFile[]
}

type ImportPlan = {
  plan_id: string
  source_root: string
  destination: ImportDestination
  items: ImportItem[]
  summary: {
    photos: number
    videos: number
    live_photos: number
    duplicates: number
    uncertain_dates: number
    conflicts: number
    total_size: number
    available_space: number | null
  }
}

type ImportResult = {
  imported: number
  skipped: number
  renamed: number
  failed: string[]
  canceled: boolean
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
  const [sourceError, setSourceError] = useState('')
  const [assetTotal, setAssetTotal] = useState(0)
  const [visibleDate, setVisibleDate] = useState('')
  const galleryRef = useRef<HTMLDivElement>(null)
  const galleryScrollTop = useRef(0)
  const loadingMore = useRef(false)
  const scanSourceRef = useRef<(id: number) => Promise<void>>(async () => {})
  const [galleryWidth, setGalleryWidth] = useState(1000)
  const [selectedYear, setSelectedYear] = useState<string | null>(null)
  const [zoom, setZoom] = useState(1)
  const [zoomMode, setZoomMode] = useState<'fit' | 'actual'>('fit')
  const [metadataOpen, setMetadataOpen] = useState(false)
  const [pan, setPan] = useState({ x: 0, y: 0 })
  const panRef = useRef({ x: 0, y: 0 })
  const dragStartRef = useRef<{ x: number; y: number } | null>(null)
  const panFrameRef = useRef<number | null>(null)
  const viewerStageRef = useRef<HTMLDivElement>(null)
  const viewerImageRef = useRef<HTMLImageElement>(null)
  const [viewerNaturalSize, setViewerNaturalSize] = useState({ width: 0, height: 0 })
  const [viewerFitSize, setViewerFitSize] = useState({ width: 0, height: 0 })
  const [livePlayingId, setLivePlayingId] = useState<number | null>(null)
  const [livePinned, setLivePinned] = useState(false)
  const [destinations, setDestinations] = useState<ImportDestination[]>([])
  const [importSource, setImportSource] = useState('')
  const [selectedDestinationId, setSelectedDestinationId] = useState<number | null>(null)
  const [importPlan, setImportPlan] = useState<ImportPlan | null>(null)
  const [selectedImportIds, setSelectedImportIds] = useState<string[]>([])
  const [importResult, setImportResult] = useState<ImportResult | null>(null)
  const [importError, setImportError] = useState('')
  const [importBusy, setImportBusy] = useState(false)
  const [importProgress, setImportProgress] = useState<{ processed: number; total: number; current_file: string } | null>(null)

  const refresh = async () => {
    const [nextSources, nextAssets, total, nextDestinations] = await Promise.all([
      invoke<Source[]>('list_sources'),
      invoke<Asset[]>('list_assets', { limit: 500, offset: 0 }),
      invoke<number>('count_assets'),
      invoke<ImportDestination[]>('list_destinations'),
    ])
    const sourcesBeingChecked = nextSources.map((source) =>
      source.availability === 'available' ? { ...source, availability: 'checking' } : source,
    )
    setSources(sourcesBeingChecked)
    setAssets(nextAssets)
    setAssetTotal(total)
    setDestinations(nextDestinations)
    setSelectedDestinationId((current) => current ?? nextDestinations[0]?.id ?? null)
    setSourcesById(Object.fromEntries(sourcesBeingChecked.map((source) => [source.id, source])))
    nextSources.forEach((source) => {
      void invoke<Source>('refresh_source_availability', { id: source.id })
        .then((checkedSource) => {
          setSources((current) => current.map((item) =>
            item.id === checkedSource.id ? checkedSource : item,
          ))
          setSourcesById((current) => ({ ...current, [checkedSource.id]: checkedSource }))
          if (
            ['offline', 'inaccessible'].includes(source.availability)
            && checkedSource.availability === 'available'
          ) {
            void scanSourceRef.current(source.id)
          }
        })
        .catch((error: unknown) => setSourceError(String(error)))
    })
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

  useEffect(() => {
    let unlisten: (() => void) | undefined
    void listen<{ processed: number; total: number; current_file: string; canceled: boolean }>(
      'import-progress',
      (event) => {
        setImportProgress(event.payload)
        if (event.payload.processed >= event.payload.total || event.payload.canceled) {
          window.setTimeout(() => setImportProgress(null), 800)
        }
      },
    ).then((stop) => { unlisten = stop })
    return () => unlisten?.()
  }, [])

  const addSource = async () => {
    const selectedFolder = await open({ directory: true, multiple: false })
    if (!selectedFolder) return
    const rootPath = Array.isArray(selectedFolder) ? selectedFolder[0] : selectedFolder
    const name = rootPath.split(/[\\/]/).filter(Boolean).pop() || 'Photo Library'
    try {
      await invoke('add_source', { name, rootPath })
      setSourceError('')
      await refresh()
    } catch (error) {
      setSourceError(String(error))
    }
  }

  const removeSource = async (id: number) => {
    try {
      await invoke('remove_source', { id })
      setSourceError('')
      await refresh()
    } catch (error) {
      setSourceError(String(error))
    }
  }

  const scanSource = async (id: number) => {
    setScanProgress({ processed: 0, discovered: 0 })
    try {
      const outcome = await invoke<ScanOutcome>('scan_source', { id })
      setSourceError(
        outcome.complete || outcome.canceled
          ? ''
          : `Scan incomplete. ${outcome.inaccessible_entries} inaccessible entries were found; existing assets were retained.`,
      )
    } catch (error) {
      setSourceError(String(error))
    } finally {
      setScanProgress(null)
      await refresh()
    }
  }
  scanSourceRef.current = scanSource

  const reconnectSource = async (id: number) => {
    const selectedFolder = await open({ directory: true, multiple: false })
    if (!selectedFolder) return
    const rootPath = Array.isArray(selectedFolder) ? selectedFolder[0] : selectedFolder
    try {
      const source = await invoke<Source>('reconnect_source', { id, rootPath })
      setSourceError('')
      setSources((current) => current.map((item) => item.id === id ? source : item))
      setSourcesById((current) => ({ ...current, [id]: source }))
      await scanSource(id)
    } catch (error) {
      setSourceError(String(error))
    }
  }

  const cancelScan = async () => {
    await invoke('cancel_scan')
  }

  const addDestination = async () => {
    const selectedFolder = await open({ directory: true, multiple: false })
    if (!selectedFolder) return
    const rootPath = Array.isArray(selectedFolder) ? selectedFolder[0] : selectedFolder
    const name = rootPath.split(/[\\/]/).filter(Boolean).pop() || 'Import Destination'
    try {
      const destination = await invoke<ImportDestination>('add_destination', { name, rootPath })
      await refresh()
      setSelectedDestinationId(destination.id)
      setImportError('')
    } catch (error) {
      setImportError(String(error))
    }
  }

  const chooseImportSource = async () => {
    const selectedFolder = await open({ directory: true, multiple: false })
    if (!selectedFolder) return
    const path = Array.isArray(selectedFolder) ? selectedFolder[0] : selectedFolder
    setImportSource(path)
    setImportPlan(null)
    setImportResult(null)
    setImportError('')
  }

  const createImportPreview = async () => {
    if (!importSource || !selectedDestinationId) return
    setImportBusy(true)
    setImportError('')
    setImportResult(null)
    try {
      const plan = await invoke<ImportPlan>('plan_import', {
        sourceRoot: importSource,
        destinationId: selectedDestinationId,
      })
      setImportPlan(plan)
      setSelectedImportIds(plan.items.filter((item) => item.status !== 'duplicate').map((item) => item.id))
    } catch (error) {
      setImportError(String(error))
    } finally {
      setImportBusy(false)
    }
  }

  const executeImport = async () => {
    if (!importPlan || selectedImportIds.length === 0) return
    setImportBusy(true)
    setImportError('')
    setImportProgress({ processed: 0, total: selectedImportIds.length, current_file: '' })
    try {
      const result = await invoke<ImportResult>('execute_import', {
        planId: importPlan.plan_id,
        selectedIds: selectedImportIds,
      })
      setImportResult(result)
      if (result.imported > 0) {
        const indexedDestination = sources.find((source) => source.root_path === importPlan.destination.root_path)
        if (indexedDestination) {
          await invoke('scan_source', { id: indexedDestination.id })
          await refresh()
        }
      }
    } catch (error) {
      setImportError(String(error))
    } finally {
      setImportBusy(false)
    }
  }

  const cancelImport = async () => {
    await invoke('cancel_import')
  }

  const saveDestinationTemplate = async (destination: ImportDestination) => {
    try {
      await invoke('update_destination_template', {
        id: destination.id,
        folderTemplate: destination.folder_template,
      })
      setImportPlan(null)
    } catch (error) {
      setImportError(String(error))
      await refresh()
    }
  }

  const saveDestinationPolicies = async (destination: ImportDestination) => {
    try {
      await invoke('update_destination_policies', {
        id: destination.id,
        duplicatePolicy: destination.duplicate_policy,
        missingDatePolicy: destination.missing_date_policy,
      })
      setImportPlan(null)
    } catch (error) {
      setImportError(String(error))
      await refresh()
    }
  }

  const removeDestination = async (id: number) => {
    try {
      await invoke('remove_destination', { id })
      if (selectedDestinationId === id) setSelectedDestinationId(null)
      setImportPlan(null)
      await refresh()
    } catch (error) {
      setImportError(String(error))
    }
  }

  const mediaUrl = useCallback((asset: Asset) => {
    const source = sourcesById[asset.source_id]
    if (!source) return ''
    const absolutePath = `${source.root_path}/${asset.relative_path}`
    return convertFileSrc(absolutePath)
  }, [sourcesById])

  const canReadOriginal = useCallback((asset: Asset) => {
    const sourceAvailability = sourcesById[asset.source_id]?.availability
    return (sourceAvailability === 'available' || sourceAvailability === 'partial')
      && asset.availability !== 'missing'
      && asset.availability !== 'inaccessible'
  }, [sourcesById])

  const cachedPreviewUrl = (asset: Asset) =>
    asset.thumbnail_cache_ref ? convertFileSrc(asset.thumbnail_cache_ref) : null

  const measureViewerImage = useCallback((image: HTMLImageElement | null) => {
    if (!image) return
    const naturalWidth = image.naturalWidth
    const naturalHeight = image.naturalHeight
    if (naturalWidth <= 0 || naturalHeight <= 0) return
    setViewerNaturalSize({ width: naturalWidth, height: naturalHeight })

    const stage = viewerStageRef.current
    if (!stage) return
    const stageWidth = stage.clientWidth
    const stageHeight = stage.clientHeight
    if (stageWidth <= 0 || stageHeight <= 0) return
    const scale = Math.min(stageWidth / naturalWidth, stageHeight / naturalHeight)
    setViewerFitSize({
      width: Math.floor(naturalWidth * scale),
      height: Math.floor(naturalHeight * scale),
    })
  }, [])

  useEffect(() => {
    setViewerNaturalSize({ width: 0, height: 0 })
    setViewerFitSize({ width: 0, height: 0 })
  }, [selected?.id])

  useEffect(() => {
    measureViewerImage(viewerImageRef.current)
  }, [zoomMode, measureViewerImage])

  useEffect(() => {
    const stage = viewerStageRef.current
    if (!stage) return
    const observer = new ResizeObserver(() => measureViewerImage(viewerImageRef.current))
    observer.observe(stage)
    return () => observer.disconnect()
  }, [selected?.id, measureViewerImage])

  const previewUrl = (asset: Asset) => {
    const cachedPreview = cachedPreviewUrl(asset)
    if (cachedPreview) return cachedPreview
    return canReadOriginal(asset) ? mediaUrl(asset) : null
  }

  const availabilityLabel = (asset: Asset) => {
    const source = sourcesById[asset.source_id]
    if (source?.availability === 'offline') return 'Source offline'
    if (source?.availability === 'inaccessible') return 'Source inaccessible'
    if (asset.availability === 'missing') return 'File missing'
    if (asset.availability === 'inaccessible') return 'File inaccessible'
    if (source?.availability === 'checking') return 'Checking source'
    if (asset.availability === 'corrupt') return 'Corrupted file'
    if (asset.availability === 'unsupported') return 'Unsupported file'
    if (source?.availability === 'partial') return 'Source scan incomplete'
    return 'Available'
  }

  const hasAvailabilityIssue = (asset: Asset) =>
    asset.availability !== 'available'
    || (sourcesById[asset.source_id] !== undefined
      && sourcesById[asset.source_id].availability !== 'available')

  const sourceStatusLabel = (source: Source) => {
    if (source.availability === 'offline') return 'Offline'
    if (source.availability === 'inaccessible') return 'Inaccessible'
    if (source.availability === 'partial') return 'Scan incomplete'
    if (source.availability === 'available') return 'Available'
    if (source.availability === 'checking') return 'Checking…'
    return 'Not checked'
  }

  const liveVideoUrl = (asset: Asset) => {
    if (!asset.live_video_relative || !canReadOriginal(asset)) return ''
    const source = sourcesById[asset.source_id]
    if (!source) return ''
    return convertFileSrc(`${source.root_path}/${asset.live_video_relative}`)
  }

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

  const loadMore = useCallback(async () => {
    if (loadingMore.current || assets.length >= assetTotal) return
    loadingMore.current = true
    try {
      const next = await invoke<Asset[]>('list_assets', {
        limit: 500,
        offset: assets.length,
      })
      setAssets((current) => {
        const knownIds = new Set(current.map((item) => item.id))
        return [...current, ...next.filter((item) => !knownIds.has(item.id))]
      })
    } catch (error) {
      setSourceError(String(error))
    } finally {
      loadingMore.current = false
    }
  }, [assets.length, assetTotal])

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
    const availableWidth = Math.max(0, galleryWidth - 16)
    const tileSize = columnCount > 0
      ? (availableWidth - (columnCount - 1) * 3) / columnCount
      : thumbnailSize
    const headerHeight = viewMode === 'Months' ? 52 : 0
    const gridHeight = gridRows * tileSize + Math.max(0, gridRows - 1) * 3
    return headerHeight + gridHeight + 18
  }

  const rowVirtualizer = useVirtualizer({
    count: virtualRows.length,
    getScrollElement: () => galleryRef.current,
    estimateSize: (index) => rowHeight(virtualRows[index]),
    overscan: 3,
  })

  useEffect(() => {
    rowVirtualizer.measure()
  }, [thumbnailSize, galleryWidth, viewMode, virtualRows, rowVirtualizer])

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
      if (viewMode === 'All') {
        const threshold = element.scrollTop + 60
        const items = rowVirtualizer.getVirtualItems()
        const current = items.find((item) => item.start <= threshold && item.end > threshold)
          ?? items.find((item) => item.end > threshold)
        if (current) setVisibleDate(virtualRows[current.index]?.label || '')
      }
      if (element.scrollHeight - element.scrollTop - element.clientHeight < 600) {
        void loadMore()
      }
    }
    element.addEventListener('scroll', handleScroll, { passive: true })
    handleScroll()
    return () => element.removeEventListener('scroll', handleScroll)
  }, [assets.length, assetTotal, loadMore, rowVirtualizer, virtualRows, viewMode])

  const navigateMedia = useCallback((direction: number) => {
    if (!selected) return
    const index = assets.findIndex((asset) => asset.id === selected.id)
    const next = assets[index + direction]
    if (next) {
      setSelected(next)
      setZoom(1)
      panRef.current = { x: 0, y: 0 }
      setPan(panRef.current)
    }
  }, [assets, selected])

  const openMedia = (asset: Asset) => {
    if (galleryRef.current) galleryScrollTop.current = galleryRef.current.scrollTop
    setSelected(asset)
    setZoom(1)
    setZoomMode('fit')
    panRef.current = { x: 0, y: 0 }
    setPan(panRef.current)
  }

  const closeMedia = useCallback(() => {
    setSelected(null)
    setMetadataOpen(false)
    setLivePlayingId(null)
    setLivePinned(false)
    window.requestAnimationFrame(() => {
      if (galleryRef.current) galleryRef.current.scrollTop = galleryScrollTop.current
    })
  }, [])

  useEffect(() => {
    if (!selected) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') closeMedia()
      if (event.key === 'ArrowLeft') navigateMedia(-1)
      if (event.key === 'ArrowRight') navigateMedia(1)
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [selected, assets, closeMedia, navigateMedia])

  useEffect(() => {
    if (!selected) return
    const index = assets.findIndex((asset) => asset.id === selected.id)
    ;[-1, 1].forEach((direction) => {
      const asset = assets[index + direction]
      if (asset?.media_type === 'image' && canReadOriginal(asset)) {
        const image = new Image()
        image.src = mediaUrl(asset)
      }
    })
  }, [selected, assets, canReadOriginal, mediaUrl])

  const revealOriginal = async () => {
    if (!selected || !canReadOriginal(selected)) return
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
            {sources.some((source) => source.availability !== 'available') && (
              <div className="source-offline-banner">
                Some sources are offline, inaccessible, or partially scanned. Cached previews remain available when present.
              </div>
            )}
            {sourceError && <div className="source-error" role="alert">{sourceError}</div>}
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
                        ref={rowVirtualizer.measureElement}
                        data-index={virtualRow.index}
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
                            {row.items[0] && previewUrl(row.items[0]) ? (
                              <img src={previewUrl(row.items[0]) ?? ''} alt="" loading="lazy" />
                            ) : (
                              <div className="media-placeholder"><ImageIcon size={24} /></div>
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
                                  {asset.live_video_relative && livePlayingId === asset.id && canReadOriginal(asset) ? (
                                    <video
                                      src={liveVideoUrl(asset)}
                                      muted
                                      autoPlay
                                      loop
                                      preload="metadata"
                                      onError={() => setLivePlayingId(null)}
                                    />
                                  ) : (
                                    previewUrl(asset) ? (
                                      <img src={previewUrl(asset) ?? ''} alt={asset.file_name} loading="lazy" />
                                    ) : (
                                      <span className="media-placeholder"><ImageIcon size={24} /></span>
                                    )
                                  )}
                                  {hasAvailabilityIssue(asset) && (
                                    <span className="availability-badge">{availabilityLabel(asset)}</span>
                                  )}
                                  {asset.live_video_relative && (
                                    <button
                                      className="live-badge"
                                      disabled={!canReadOriginal(asset)}
                                      onClick={(event) => {
                                        if (!canReadOriginal(asset)) return
                                        event.stopPropagation()
                                        setLivePinned((value) => !value)
                                        setLivePlayingId((current) => current === asset.id ? null : asset.id)
                                      }}
                                      onMouseEnter={() => {
                                        if (canReadOriginal(asset)) setLivePlayingId(asset.id)
                                      }}
                                      onMouseLeave={() => {
                                        if (!livePinned) setLivePlayingId(null)
                                      }}
                                      title="Play Live Photo"
                                    >
                                      <Play size={11} fill="currentColor" /> LIVE
                                    </button>
                                  )}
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
          <div className="import-workspace">
            <div className="import-setup">
              <div>
                <h2>Import media</h2>
                <p>Choose a source and destination. Originals are copied without modification.</p>
              </div>
              <div className="import-form-row">
                <button className="secondary-button" onClick={() => void chooseImportSource()}>
                  <FolderOpen size={16} /> {importSource ? 'Change source folder' : 'Choose source folder'}
                </button>
                <span className="import-path" title={importSource}>{importSource || 'No source selected'}</span>
              </div>
              <div className="import-form-row">
                <select
                  value={selectedDestinationId ?? ''}
                  onChange={(event) => {
                    setSelectedDestinationId(event.target.value ? Number(event.target.value) : null)
                    setImportPlan(null)
                  }}
                >
                  <option value="">Select destination</option>
                  {destinations.map((destination) => (
                    <option value={destination.id} key={destination.id}>
                      {destination.name} — {destination.root_path}
                    </option>
                  ))}
                </select>
                <button className="secondary-button" onClick={() => void addDestination()}>
                  <Plus size={15} /> Add destination
                </button>
              </div>
              {selectedDestinationId && destinations.find((destination) => destination.id === selectedDestinationId) && (
                <div className="template-hint">
                  Folder template:{' '}
                  <code>{destinations.find((destination) => destination.id === selectedDestinationId)?.folder_template}</code>
                  <span> Edit templates under Settings.</span>
                </div>
              )}
              <button
                className="primary-button"
                disabled={!importSource || !selectedDestinationId || importBusy}
                onClick={() => void createImportPreview()}
              >
                <Search size={15} /> {importBusy ? 'Preparing preview…' : 'Preview import'}
              </button>
            </div>
            {importError && <div className="import-error">{importError}</div>}
            {importProgress && (
              <div className="import-progress">
                <div>
                  <span>{importProgress.current_file ? `Copying ${importProgress.current_file}` : 'Preparing copy…'}</span>
                  <strong>{importProgress.processed} / {importProgress.total}</strong>
                </div>
                <progress max={Math.max(importProgress.total, 1)} value={importProgress.processed} />
                <button onClick={() => void cancelImport()}>Cancel</button>
              </div>
            )}
            {importPlan && (
              <div className="import-preview">
                <div className="import-summary">
                  <div><strong>{importPlan.summary.photos}</strong><span>Photos</span></div>
                  <div><strong>{importPlan.summary.videos}</strong><span>Videos</span></div>
                  <div><strong>{importPlan.summary.live_photos}</strong><span>Live Photos</span></div>
                  <div><strong>{importPlan.summary.duplicates}</strong><span>Duplicates</span></div>
                  <div><strong>{importPlan.summary.uncertain_dates}</strong><span>Review dates</span></div>
                  <div><strong>{formatFileSize(importPlan.summary.total_size)}</strong><span>To copy</span></div>
                  <div>
                    <strong>{importPlan.summary.available_space === null ? 'Unknown' : formatFileSize(importPlan.summary.available_space)}</strong>
                    <span>Space available</span>
                  </div>
                </div>
                <div className="preview-heading">
                  <div>
                    <h3>Preview paths</h3>
                    <span>{selectedImportIds.length} of {importPlan.items.length} items selected</span>
                  </div>
                  <button
                    className="text-button"
                    onClick={() => setSelectedImportIds(
                      selectedImportIds.length === importPlan.items.length
                        ? []
                        : importPlan.items.map((item) => item.id),
                    )}
                  >
                    {selectedImportIds.length === importPlan.items.length ? 'Select none' : 'Select all'}
                  </button>
                </div>
                <div className="import-items">
                  {importPlan.items.map((item) => (
                    <label className="import-item" key={item.id}>
                      <input
                        type="checkbox"
                        checked={selectedImportIds.includes(item.id)}
                        onChange={(event) => setSelectedImportIds((current) =>
                          event.target.checked
                            ? [...current, item.id]
                            : current.filter((id) => id !== item.id),
                        )}
                      />
                      <div className="import-item-main">
                        <div className="import-item-title">
                          <strong>{item.file_name}</strong>
                          <span className={`status-badge ${item.status}`}>{item.status.replace('_', ' ')}</span>
                          {item.live_photo && <span className="status-badge live">Live Photo</span>}
                        </div>
                        <small>{item.capture_date} · {item.capture_date_source}{item.uncertain_date ? ' · uncertain' : ''}</small>
                        {item.files.map((file) => (
                          <code className="import-target" key={file.source_relative_path}>
                            {file.duplicate ? 'Already exists · ' : ''}{file.destination_relative_path}
                          </code>
                        ))}
                      </div>
                    </label>
                  ))}
                  {importPlan.items.length === 0 && <p className="no-import-items">No supported media files were found.</p>}
                </div>
                <div className="import-footer">
                  <span>Review proposed names and uncertain dates before copying.</span>
                  <button
                    className="primary-button"
                    disabled={selectedImportIds.length === 0 || importBusy}
                    onClick={() => void executeImport()}
                  >
                    <Import size={15} /> {importBusy ? 'Copying…' : 'Import selected'}
                  </button>
                </div>
              </div>
            )}
            {importResult && (
              <div className="import-result">
              <strong>{importResult.canceled ? 'Import canceled' : 'Import finished'}</strong>
                <span>{importResult.imported} copied · {importResult.skipped} skipped · {importResult.renamed} renamed · {importResult.failed.length} failed</span>
                {importResult.failed.map((failure) => <small key={failure}>{failure}</small>)}
              </div>
            )}
          </div>
        )}

        {section === 'Settings' && (
          <div className="panel settings-panel">
            <h2>Library sources</h2>
            {sourceError && <div className="source-error" role="alert">{sourceError}</div>}
            {sources.length === 0 && <p>No source folders configured.</p>}
            {sources.map((source) => (
              <div className="source-row" key={source.id}>
                <div>
                  <strong>{source.name}</strong>
                  <span>{source.root_path}</span>
                  <span className={`source-status ${source.availability}`}>
                    {sourceStatusLabel(source)}
                  </span>
                </div>
                <div className="source-actions">
                  <button
                    className="icon-button"
                    title={source.availability === 'available' ? 'Relocate source' : 'Reconnect source'}
                    onClick={() => void reconnectSource(source.id)}
                  >
                    <FolderOpen size={16} />
                  </button>
                  <button className="icon-button" title="Scan" onClick={() => void scanSource(source.id)}><ScanLine size={16} /></button>
                  <button className="icon-button danger" title="Remove" onClick={() => void removeSource(source.id)}><Trash2 size={16} /></button>
                </div>
              </div>
            ))}
            <button className="primary-button" onClick={addSource}><Plus size={16} /> Add source folder</button>
            <h2 className="destination-section-title">Import destinations</h2>
            {destinations.length === 0 && <p>No import destinations configured.</p>}
            {destinations.map((destination) => (
              <div className="destination-row" key={destination.id}>
                <div className="destination-location">
                  <strong>{destination.name}</strong>
                  <span>{destination.root_path}</span>
                </div>
                <label>
                  <span>Folder template</span>
                  <input
                    value={destination.folder_template}
                    onChange={(event) => {
                      const folderTemplate = event.target.value
                      setDestinations((current) => current.map((item) =>
                        item.id === destination.id ? { ...item, folder_template: folderTemplate } : item,
                      ))
                    }}
                    onBlur={() => void saveDestinationTemplate(destination)}
                  />
                </label>
                <label>
                  <span>Duplicate handling</span>
                  <select
                    value={destination.duplicate_policy}
                    onChange={(event) => {
                      const duplicatePolicy = event.target.value
                      setDestinations((current) => current.map((item) =>
                        item.id === destination.id ? { ...item, duplicate_policy: duplicatePolicy } : item,
                      ))
                      void saveDestinationPolicies({ ...destination, duplicate_policy: duplicatePolicy })
                    }}
                  >
                    <option value="skip">Skip exact duplicates</option>
                    <option value="copy">Import duplicates anyway</option>
                  </select>
                </label>
                <label>
                  <span>Missing capture date</span>
                  <select
                    value={destination.missing_date_policy}
                    onChange={(event) => {
                      const missingDatePolicy = event.target.value
                      setDestinations((current) => current.map((item) =>
                        item.id === destination.id ? { ...item, missing_date_policy: missingDatePolicy } : item,
                      ))
                      void saveDestinationPolicies({ ...destination, missing_date_policy: missingDatePolicy })
                    }}
                  >
                    <option value="filesystem">Use filesystem date</option>
                    <option value="unknown">Place under Unknown</option>
                  </select>
                </label>
                <button className="icon-button danger" title="Remove destination" onClick={() => void removeDestination(destination.id)}>
                  <Trash2 size={16} />
                </button>
              </div>
            ))}
            <button className="primary-button" onClick={() => void addDestination()}><Plus size={16} /> Add import destination</button>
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
                      panRef.current = { x: 0, y: 0 }
                      setPan(panRef.current)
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
              <button
                className="icon-button"
                title="Reveal in Finder or Explorer"
                disabled={!canReadOriginal(selected)}
                onClick={() => void revealOriginal()}
              >
                <FolderOpen size={17} />
              </button>
              <button className="icon-button" title="Metadata" onClick={() => setMetadataOpen((value) => !value)}>
                <Info size={17} />
              </button>
              {selected.live_video_relative && (
                <button
                  className="icon-button live-viewer-button"
                  title="Play Live Photo"
                  disabled={!canReadOriginal(selected)}
                  onClick={() => {
                    if (!canReadOriginal(selected)) return
                    setLivePinned((value) => !value)
                    setLivePlayingId((current) => current === selected.id ? null : selected.id)
                  }}
                  onMouseEnter={() => {
                    if (canReadOriginal(selected)) setLivePlayingId(selected.id)
                  }}
                  onMouseLeave={() => {
                    if (!livePinned) setLivePlayingId(null)
                  }}
                >
                  <Play size={15} fill="currentColor" />
                </button>
              )}
              <button className="icon-button" title="Full screen" onClick={() => void toggleFullscreen()}>
                <Maximize size={17} />
              </button>
            </div>
          </div>
          <button className="viewer-arrow left" onClick={() => navigateMedia(-1)}><ChevronLeft size={26} /></button>
          <div className="viewer-media">
            {selected.media_type === 'video' && canReadOriginal(selected) ? (
              <video src={mediaUrl(selected)} controls autoPlay muted />
            ) : (
              <div
                ref={viewerStageRef}
                className={`viewer-image-stage ${zoomMode} ${zoom > 1 || zoomMode === 'actual' ? 'can-pan' : ''}`}
                onWheel={(event) => {
                  event.preventDefault()
                  setZoom((value) => {
                    const next = Math.min(6, Math.max(0.5, value + (event.deltaY < 0 ? 0.25 : -0.25)))
                    if (zoomMode === 'fit' && next <= 1) {
                      panRef.current = { x: 0, y: 0 }
                      setPan(panRef.current)
                    }
                    return next
                  })
                }}
                onPointerDown={(event) => {
                  if (zoom <= 1 && zoomMode !== 'actual') return
                  dragStartRef.current = {
                    x: event.clientX - panRef.current.x,
                    y: event.clientY - panRef.current.y,
                  }
                  event.currentTarget.classList.add('is-dragging')
                  event.currentTarget.setPointerCapture(event.pointerId)
                }}
                onPointerMove={(event) => {
                  if (!dragStartRef.current) return
                  const next = {
                    x: event.clientX - dragStartRef.current.x,
                    y: event.clientY - dragStartRef.current.y,
                  }
                  panRef.current = next
                  if (panFrameRef.current !== null) return
                  panFrameRef.current = window.requestAnimationFrame(() => {
                    panFrameRef.current = null
                    setPan(panRef.current)
                  })
                }}
                onPointerUp={(event) => {
                  dragStartRef.current = null
                  event.currentTarget.classList.remove('is-dragging')
                  if (event.currentTarget.hasPointerCapture(event.pointerId)) {
                    event.currentTarget.releasePointerCapture(event.pointerId)
                  }
                }}
                onPointerCancel={(event) => {
                  dragStartRef.current = null
                  event.currentTarget.classList.remove('is-dragging')
                }}
              >
                {selected.live_video_relative && livePlayingId === selected.id && canReadOriginal(selected) ? (
                  <video
                    className="live-viewer-video"
                    src={liveVideoUrl(selected)}
                    autoPlay
                    loop
                    playsInline
                    onLoadedData={(event) => {
                      void event.currentTarget.play().catch((error: unknown) => {
                        console.error('Live Photo audio playback failed:', error)
                      })
                    }}
                    onError={() => setLivePlayingId(null)}
                  />
                ) : !canReadOriginal(selected)
                  || (selected.media_type === 'image'
                    && ['corrupt', 'unsupported'].includes(selected.availability)) ? (
                  <div className="offline-preview">
                    {cachedPreviewUrl(selected) && (
                      <img
                        ref={viewerImageRef}
                        src={cachedPreviewUrl(selected) ?? ''}
                        alt={selected.file_name}
                        draggable={false}
                        onLoad={(event) => measureViewerImage(event.currentTarget)}
                        style={
                          zoomMode === 'fit'
                            ? {
                                width: viewerFitSize.width > 0 ? `${viewerFitSize.width}px` : '100%',
                                height: viewerFitSize.height > 0 ? `${viewerFitSize.height}px` : '100%',
                                objectFit: 'contain',
                                transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                              }
                            : {
                                width: viewerNaturalSize.width > 0 ? `${viewerNaturalSize.width}px` : 'auto',
                                height: viewerNaturalSize.height > 0 ? `${viewerNaturalSize.height}px` : 'auto',
                                objectFit: 'contain',
                                transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                              }
                        }
                      />
                    )}
                    {!cachedPreviewUrl(selected) && (
                      <div className="media-placeholder"><ImageIcon size={32} /></div>
                    )}
                    <span>{availabilityLabel(selected)}{cachedPreviewUrl(selected) ? ' · showing cached preview' : ''}</span>
                  </div>
                ) : (
                  <img
                    ref={viewerImageRef}
                    src={mediaUrl(selected)}
                    alt={selected.file_name}
                    draggable={false}
                    onLoad={(event) => measureViewerImage(event.currentTarget)}
                    style={
                      zoomMode === 'fit'
                        ? {
                            width: viewerFitSize.width > 0 ? `${viewerFitSize.width}px` : '100%',
                            height: viewerFitSize.height > 0 ? `${viewerFitSize.height}px` : '100%',
                            objectFit: 'contain',
                            transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                          }
                        : {
                            width: viewerNaturalSize.width > 0 ? `${viewerNaturalSize.width}px` : 'auto',
                            height: viewerNaturalSize.height > 0 ? `${viewerNaturalSize.height}px` : 'auto',
                            objectFit: 'contain',
                            transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                          }
                    }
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
                <dt>Availability</dt><dd>{availabilityLabel(selected)}</dd>
              </dl>
            </aside>
          )}
        </div>
      )}
    </div>
  )
}

export default App
