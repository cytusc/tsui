import { useEffect, useState, type ReactNode } from 'react'
import {
  AlertTriangle,
  Download,
  ExternalLink,
  LoaderCircle,
  RefreshCw,
  type LucideIcon,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { bytesShort, useStore } from '@/lib/store'
import {
  componentLabel,
  formatDuration,
  formatReleaseDate,
  formatWhen,
  isActivePhase,
  phaseText,
  type UpdateCandidate,
  type UpdateSnapshot,
  type UpdateTask,
} from '@/lib/update'
import { useUpdate } from '@/lib/update-store'
import { cn } from '@/lib/utils'

interface CapsuleInfo {
  text: string
  hint?: string
  title: string
  icon: LucideIcon
  spin?: boolean
  tone: 'primary' | 'danger'
}

function capsuleInfo(s: UpdateSnapshot | null, reconnecting: boolean, timedOut: boolean): CapsuleInfo | null {
  const task = s?.task
  if (!s || !task) {
    return s?.candidate ? candidateCapsule(s) : null
  }
  if (isActivePhase(task.phase)) {
    if (timedOut) {
      return { text: '重连超时', title: '暂时无法确认更新结果，点击查看恢复方法', icon: AlertTriangle, tone: 'danger' }
    }
    if (reconnecting || task.phase === 'restarting') {
      return {
        text: '重连中',
        title: '项目更新：正在重启并验证，等待面板重新连接',
        icon: RefreshCw,
        spin: true,
        tone: 'primary',
      }
    }
    if (task.phase === 'downloading') {
      const percent = task.total > 0 ? Math.min(100, Math.floor((task.downloaded / task.total) * 100)) : null
      return {
        text: percent != null ? `下载 ${percent}%` : '下载中',
        title: percent != null ? `项目更新：正在下载 ${percent}%` : '项目更新：正在下载',
        icon: Download,
        tone: 'primary',
      }
    }
    if (task.phase === 'verifying') {
      return { text: '校验中', title: '项目更新：正在校验安装包', icon: LoaderCircle, spin: true, tone: 'primary' }
    }
    return { text: '安装中', title: '项目更新：正在安装并准备切换', icon: LoaderCircle, spin: true, tone: 'primary' }
  }
  if (task.phase === 'failed' && task.from === s.current) {
    return {
      text: '更新失败',
      title: task.error ? `更新失败：${task.error}` : '项目更新失败，点击查看原因与恢复方式',
      icon: AlertTriangle,
      tone: 'danger',
    }
  }
  if (s.candidate) return candidateCapsule(s)
  return null
}

function candidateCapsule(s: UpdateSnapshot): CapsuleInfo {
  const candidate = s.candidate as UpdateCandidate
  return {
    text: '更新',
    hint: s.needs_recheck ? '需复查' : undefined,
    title: `发现新版本 v${candidate.version}${s.needs_recheck ? '（最近一次检查失败，需复查）' : ''}`,
    icon: Download,
    tone: 'primary',
  }
}

/** 顶栏「项目更新」胶囊：下载进度 / 校验 / 安装 / 重连 / 失败 / 有新版本。 */
export function UpdateCapsule() {
  const { snapshot, reconnecting, longDisconnected, openUpdate } = useUpdate()
  const info = capsuleInfo(snapshot, reconnecting, longDisconnected)
  if (!info) return null
  const Icon = info.icon
  return (
    <button
      type="button"
      onClick={openUpdate}
      title={info.title}
      aria-label={info.title}
      className={cn(
        'inline-flex h-[26px] flex-none items-center gap-1.5 whitespace-nowrap rounded-full px-2.5 text-[11.5px] font-medium transition-[filter] duration-150 outline-none hover:brightness-95 focus-visible:ring-2 focus-visible:ring-ring/50 max-[860px]:px-2',
        info.tone === 'danger' ? 'bg-destructive-soft text-destructive' : 'bg-primary-soft text-primary',
      )}
    >
      <Icon size={13} strokeWidth={2} className={cn('shrink-0', info.spin && 'animate-spin')} aria-hidden="true" />
      <span className="max-[860px]:hidden">{info.text}</span>
      {info.hint && <span className="hidden text-[10px] font-normal opacity-75 min-[861px]:inline">{info.hint}</span>}
    </button>
  )
}

function pickTarget(candidate: UpdateCandidate | null | undefined): UpdateCandidate | null {
  if (!candidate) return null
  if (candidate.installable) return candidate
  if (candidate.transition?.installable) return candidate.transition
  return candidate
}

function isTransition(candidate: UpdateCandidate | null | undefined, target: UpdateCandidate | null): boolean {
  return Boolean(candidate && target && candidate.version !== target.version)
}

function safeReleaseUrl(url: string): string | null {
  return url.startsWith('https://github.com/cytusc/tsui/releases') ? url : null
}

function crossMinor(current: string, target: string): boolean {
  return current.split('.').slice(0, 2).join('.') !== target.split('.').slice(0, 2).join('.')
}

function InfoRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex items-start justify-between gap-3 border-b border-line-2 py-2 last:border-b-0">
      <span className="shrink-0 text-[11.5px] text-muted-foreground">{label}</span>
      <span className="min-w-0 text-right text-[12px] text-fg-2 [overflow-wrap:anywhere]">{children}</span>
    </div>
  )
}

function Notice({ tone = 'warn', children }: { tone?: 'warn' | 'error' | 'info'; children: ReactNode }) {
  return (
    <div
      className={cn(
        'rounded-lg px-2.5 py-2 text-[11.5px] leading-relaxed [overflow-wrap:anywhere]',
        tone === 'error' ? 'bg-destructive-soft text-destructive' : tone === 'warn' ? 'bg-amber-soft text-amber' : 'bg-primary-soft text-fg-2',
      )}
    >
      {children}
    </div>
  )
}

function VersionPanel({ clock }: { clock: number }) {
  const { snapshot: s, loaded, error, connected, refresh, checkNow, checkingBusy, openUpdate, closeDialog } = useUpdate()
  if (!s) {
    return (
      <>
        <DialogHeader>
          <DialogTitle>版本与更新</DialogTitle>
          <DialogDescription>{loaded ? '暂时无法读取版本信息' : '正在读取版本信息…'}</DialogDescription>
        </DialogHeader>
        <DialogBody>
          {error && <Notice tone="error">无法读取更新状态：{error}</Notice>}
          {!loaded && (
            <div className="flex items-center justify-center gap-2 py-5 text-xs text-muted-foreground">
              <LoaderCircle className="size-4 animate-spin" />
              正在读取…
            </div>
          )}
        </DialogBody>
        <DialogFooter>
          <Button size="sm" variant="secondary" onClick={() => void refresh()}>
            重试
          </Button>
          <Button size="sm" variant="ghost" onClick={closeDialog}>
            关闭
          </Button>
        </DialogFooter>
      </>
    )
  }
  const retryLeft = s.manual_retry_at ? s.manual_retry_at * 1000 - clock : 0
  const retryBlocked = retryLeft > 0
  const checking = s.checking || checkingBusy
  const candidate = s.candidate
  const task = s.task

  return (
    <>
      <DialogHeader>
        <DialogTitle>版本与更新</DialogTitle>
        <DialogDescription>
          当前运行 TSUI v{s.current} · {s.platform_label}
        </DialogDescription>
      </DialogHeader>
      <DialogBody className="space-y-3">
        <div className="rounded-xl border border-line-2 bg-card-2 px-3 py-1">
          <InfoRow label="当前版本">
            <span className="font-mono">v{s.current}</span>
            {s.dev && <span className="ml-1.5 text-[10.5px] text-amber">开发版</span>}
          </InfoRow>
          <InfoRow label="运行平台">{s.platform_label}</InfoRow>
          <InfoRow label="安装支持">
            {s.install_supported ? '支持在线安装' : <span className="text-amber">{s.blocked_reason ?? '当前运行方式不支持在线安装'}</span>}
          </InfoRow>
          <InfoRow label="最近检查">
            {formatWhen(s.checked_at)}
            {checking && <span className="ml-1.5 text-primary">检查中…</span>}
          </InfoRow>
          <InfoRow label="最近成功">{formatWhen(s.succeeded_at)}</InfoRow>
          {!connected && (
            <InfoRow label="连接状态">
              <span className="text-amber">控制面板暂时不可达</span>
            </InfoRow>
          )}
        </div>

        {s.needs_recheck && (
          <Notice tone="warn">
            最近一次检查失败，已保留上次发现的版本信息，需复查后再安装。{s.last_error ? `原因：${s.last_error}` : ''}
          </Notice>
        )}
        {!s.needs_recheck && s.last_error && <Notice tone="warn">最近一次检查失败：{s.last_error}</Notice>}

        {candidate && (
          <div className="rounded-xl border border-line-2 bg-card-2 p-3">
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <p className="text-[12.5px] font-medium">
                  发现新版本 <span className="font-mono">v{candidate.version}</span>
                </p>
                <p className="mt-0.5 text-[11.5px] leading-relaxed text-muted-foreground">
                  {candidate.installable
                    ? `预计下载 ${bytesShort(candidate.size)}`
                    : (candidate.blocked_reason ?? '当前不能直接安装')}
                  {candidate.transition?.installable && !candidate.installable
                    ? ` · 可先升级到过渡版本 v${candidate.transition.version}`
                    : ''}
                </p>
              </div>
              <Button size="sm" onClick={openUpdate}>
                查看更新
              </Button>
            </div>
          </div>
        )}

        {task && (
          <div className="rounded-xl border border-line-2 bg-card-2 p-3 text-[11.5px] text-fg-2">
            <p className="text-[12px] font-medium text-foreground">最近任务</p>
            <p className="mt-1">
              v{task.from} → v{task.to} · {phaseText(task.phase)}
              {task.stage ? `（${task.stage}）` : ''}
            </p>
            {task.error && <p className="mt-1 text-destructive [overflow-wrap:anywhere]">{task.error}</p>}
            {task.rollback && task.phase === 'failed' && (
              <p className="mt-1 text-muted-foreground">
                回滚结果：{task.rollback === 'ok' ? '已恢复旧版' : task.rollback}
              </p>
            )}
            {isActivePhase(task.phase) && (
              <Button size="sm" variant="secondary" className="mt-2" onClick={openUpdate}>
                查看更新进度
              </Button>
            )}
          </div>
        )}
      </DialogBody>
      <DialogFooter>
        <Button
          className="mr-auto"
          size="sm"
          variant="secondary"
          disabled={checking || retryBlocked}
          onClick={() => void checkNow()}
        >
          {checking ? '正在检查…' : retryBlocked ? `下次可检查：${formatDuration(retryLeft)}` : '检查更新'}
        </Button>
        <Button size="sm" variant="ghost" onClick={closeDialog}>
          关闭
        </Button>
      </DialogFooter>
    </>
  )
}

function TaskProgress({ task }: { task: UpdateTask }) {
  const { snapshot, reconnecting, longDisconnected, disconnectedFor, refresh } = useUpdate()
  const percent = task.total > 0 ? Math.min(100, Math.floor((task.downloaded / task.total) * 100)) : null
  const busy = reconnecting || task.phase === 'verifying' || task.phase === 'installing' || task.phase === 'restarting'
  const title = longDisconnected
    ? '面板重连超时'
    : reconnecting
      ? '正在重启并验证新版'
      : task.phase === 'downloading'
        ? task.stage || '正在下载安装包'
        : phaseText(task.phase)
  return (
    <div className="space-y-2 rounded-xl border border-line-2 bg-card-2 p-3">
      <div className="flex items-center gap-2 text-[12.5px] font-medium">
        {busy && !longDisconnected && <LoaderCircle className="size-3.5 shrink-0 animate-spin text-primary" />}
        <span className="min-w-0">{title}</span>
        <span className="ml-auto shrink-0 text-[11.5px] font-normal text-muted-foreground">
          {longDisconnected ? '等待手动重连' : reconnecting ? '重连中' : phaseText(task.phase)}
        </span>
      </div>
      {task.phase === 'downloading' && !reconnecting && (
        <>
          <div className="h-1.5 overflow-hidden rounded-full bg-secondary">
            {percent != null ? (
              <div className="h-full rounded-full bg-primary transition-[width] duration-300" style={{ width: `${percent}%` }} />
            ) : (
              <div className="h-full w-1/3 animate-pulse rounded-full bg-primary" />
            )}
          </div>
          <p className="text-[11.5px] tabular-nums text-muted-foreground">
            {percent != null
              ? `已下载 ${bytesShort(task.downloaded)} / ${bytesShort(task.total)}（${percent}%）`
              : `已下载 ${bytesShort(task.downloaded)}`}
          </p>
        </>
      )}
      {task.phase === 'verifying' && !reconnecting && (
        <p className="text-[11.5px] leading-relaxed text-muted-foreground">
          正在核对安装包大小、SHA-256、签名清单与文件结构，校验通过后才会进入安装。
        </p>
      )}
      {(reconnecting || task.phase === 'installing' || task.phase === 'restarting') && (
        <>
          <p className="text-[11.5px] leading-relaxed text-muted-foreground">
            {longDisconnected
              ? snapshot?.platform === 'windows-x64'
                ? '暂时无法确认升级结果。请先点击“立即重连”。若托盘和更新执行器均已退出，请从原安装目录启动 tsubasa-tui.exe。不要重复安装或删除更新目录。'
                : '暂时无法确认升级结果。请先点击“立即重连”，仍无法连接时请检查设备上的面板服务。'
              : reconnecting
                ? '正在等待面板恢复连接，后台任务独立运行。'
                : task.phase === 'restarting'
                  ? '新版本已启动，正在验证接口、首页与关键资源。'
                  : '正在替换程序与 Web 资源，随后自动重启面板。'}
          </p>
          {reconnecting && (
            <div className="flex flex-wrap items-center gap-2">
              <span className={cn('text-[11.5px]', longDisconnected ? 'text-amber' : 'text-muted-foreground')}>
                {longDisconnected
                  ? `已等待 ${formatDuration(disconnectedFor)}，自动重试已暂停`
                  : '正在重新连接面板…'}
              </span>
              {longDisconnected && (
                <Button size="sm" variant="secondary" onClick={() => void refresh()}>
                  立即重连
                </Button>
              )}
            </div>
          )}
        </>
      )}
    </div>
  )
}

function ConfirmNotices({
  s,
  target,
  candidate,
  pendingChanges,
  hasUnsavedDraft,
  cancelled,
}: {
  s: UpdateSnapshot
  target: UpdateCandidate | null
  candidate: UpdateCandidate | null
  pendingChanges: string[]
  hasUnsavedDraft: boolean
  cancelled: boolean
}) {
  const transition = isTransition(candidate, target)
  return (
    <>
      {!s.install_supported && s.blocked_reason && <Notice tone="warn">{s.blocked_reason}</Notice>}
      {target && !target.installable && (
        <Notice tone="error">无法安装：{target.blocked_reason ?? '当前版本不能直接安装'}</Notice>
      )}
      {transition && candidate && target && (
        <Notice tone="warn">
          当前版本 v{s.current} 低于 v{candidate.version} 的最低可直接升级版本 v{candidate.min_version}，将先安装过渡版本 v
          {target.version}；完成后再检查下一版本。
        </Notice>
      )}
      {pendingChanges.length > 0 && (
        <Notice tone="warn">
          有 {pendingChanges.length} 项待确认的配置改动，重启可能使配置生效。请先在顶部「待确认」里处理后再更新。
        </Notice>
      )}
      {hasUnsavedDraft && (
        <Notice tone="warn">设置页有尚未保存的编辑，请先保存或放弃后再更新，避免重启丢失改动。</Notice>
      )}
      {cancelled && <Notice tone="info">已取消下载并清理临时文件，可随时重新开始。</Notice>}
    </>
  )
}

function UpdatePanel({ hasUnsavedDraft }: { hasUnsavedDraft: boolean }) {
  const {
    snapshot: s,
    reconnecting,
    install,
    cancel,
    checkNow,
    checkingBusy,
    mutating,
    closeDialog,
  } = useUpdate()
  const { pendingChanges, online } = useStore()

  if (!s) {
    return (
      <>
        <DialogHeader>
          <DialogTitle>更新 TSUI</DialogTitle>
          <DialogDescription>正在读取更新状态…</DialogDescription>
        </DialogHeader>
        <DialogBody>
          <div className="flex items-center justify-center gap-2 py-5 text-xs text-muted-foreground">
            <LoaderCircle className="size-4 animate-spin" />
            正在读取…
          </div>
        </DialogBody>
      </>
    )
  }

  const task = s.task
  const activeTask = task && isActivePhase(task.phase) ? task : null
  const failedTask = task && task.phase === 'failed' && task.from === s.current ? task : null
  const candidate = s.candidate ?? null
  const target = pickTarget(candidate)

  if (activeTask) {
    const canCancel = activeTask.phase === 'downloading' && !reconnecting
    return (
      <>
        <DialogHeader>
          <DialogTitle>更新 TSUI</DialogTitle>
          <DialogDescription>更新正在后台进行，关闭弹窗或浏览器不会取消任务。</DialogDescription>
        </DialogHeader>
        <DialogBody className="space-y-3">
          <div className="flex items-baseline gap-2">
            <span className="font-mono text-base font-semibold">v{activeTask.from}</span>
            <span className="text-muted-foreground">→</span>
            <span className="font-mono text-base font-semibold text-primary">v{activeTask.to}</span>
          </div>
          <TaskProgress task={activeTask} />
        </DialogBody>
        <DialogFooter>
          {canCancel ? (
            <Button size="sm" variant="secondary" disabled={mutating} onClick={() => void cancel(activeTask.id)}>
              {mutating ? '正在取消…' : '取消下载'}
            </Button>
          ) : (
            <span className="mr-auto text-[11px] text-muted-foreground">进入切换后不能取消</span>
          )}
          <Button size="sm" variant="ghost" onClick={closeDialog}>
            关闭
          </Button>
        </DialogFooter>
      </>
    )
  }

  if (failedTask) {
    const retryTarget = target && target.installable ? target : null
    const blocked =
      !s.install_supported ||
      !retryTarget ||
      pendingChanges.length > 0 ||
      hasUnsavedDraft
    return (
      <>
        <DialogHeader>
          <DialogTitle>更新 TSUI</DialogTitle>
          <DialogDescription>上次更新未完成，当前仍运行 v{s.current}。</DialogDescription>
        </DialogHeader>
        <DialogBody className="space-y-3">
          <AlsoFailure task={failedTask} current={s.current} />
          <ConfirmNotices
            s={s}
            target={retryTarget ?? target}
            candidate={candidate}
            pendingChanges={pendingChanges}
            hasUnsavedDraft={hasUnsavedDraft}
            cancelled={false}
          />
        </DialogBody>
        <DialogFooter>
          <Button className="mr-auto" size="sm" variant="ghost" onClick={closeDialog}>
            关闭
          </Button>
          {retryTarget ? (
            <Button
              size="sm"
              disabled={blocked || mutating}
              onClick={() => void install(retryTarget.version)}
            >
              {mutating ? '正在开始…' : '重试下载并更新'}
            </Button>
          ) : (
            <Button
              size="sm"
              variant="secondary"
              disabled={checkingBusy || s.checking}
              onClick={() => void checkNow()}
            >
              {checkingBusy || s.checking ? '正在检查…' : '重新检查更新'}
            </Button>
          )}
        </DialogFooter>
      </>
    )
  }

  if (!target) {
    return (
      <>
        <DialogHeader>
          <DialogTitle>更新 TSUI</DialogTitle>
          <DialogDescription>当前没有可安装的新版本。</DialogDescription>
        </DialogHeader>
        <DialogBody>
          <p className="text-[12px] leading-relaxed text-muted-foreground">
            目标版本可能已经变化或发布被撤回。当前运行 v{s.current}，可重新检查更新。
          </p>
        </DialogBody>
        <DialogFooter>
          <Button size="sm" variant="ghost" onClick={closeDialog}>
            关闭
          </Button>
          <Button size="sm" variant="secondary" disabled={checkingBusy || s.checking} onClick={() => void checkNow()}>
            {checkingBusy || s.checking ? '正在检查…' : '检查更新'}
          </Button>
        </DialogFooter>
      </>
    )
  }

  const transition = isTransition(candidate, target)
  const published = formatReleaseDate(target.published_at)
  const releaseUrl = safeReleaseUrl(target.release_url)
  const components = target.restart.map(componentLabel)
  const blocked =
    !target.installable ||
    !s.install_supported ||
    pendingChanges.length > 0 ||
    hasUnsavedDraft ||
    mutating
  const cancelled = task?.phase === 'cancelled' && task.to === target.version

  const platformImpact =
    s.platform === 'windows-x64'
      ? online
        ? 'Windows 受管内核正在运行，更新期间代理连接会短暂中断，完成后自动恢复；托盘会重新启动，不会重复打开浏览器。'
        : '更新会重启托盘与面板，完成后自动恢复托盘，不会重复打开浏览器；保留当前配置与内核。'
      : s.platform === 'linux-arm64'
        ? '面板服务会短暂重启；网关正在运行时继续使用旧进程，配套组件在下次重启网关后生效，现有配置与服务启用状态保持不变。'
        : ''

  return (
    <>
      <DialogHeader>
        <DialogTitle>{transition ? '更新 TSUI · 过渡版本' : '更新 TSUI'}</DialogTitle>
        <DialogDescription>确认后将下载、校验并安装所选版本。</DialogDescription>
      </DialogHeader>
      <DialogBody className="space-y-3">
        <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
          <span className="font-mono text-lg font-semibold tracking-tight">v{s.current}</span>
          <span className="text-muted-foreground">→</span>
          <span className="font-mono text-lg font-semibold tracking-tight text-primary">v{target.version}</span>
          {published && <span className="ml-auto text-[11.5px] text-muted-foreground">{published} 发布</span>}
        </div>

        <div className="space-y-1.5 text-[12px] leading-relaxed text-fg-2">
          <p>更新程序和 Web 面板，保留当前配置与内核。面板将短暂离线。</p>
          {platformImpact && <p>{platformImpact}</p>}
          {components.length > 0 && (
            <p className="text-[11.5px] text-muted-foreground">涉及组件：{components.join('、')}</p>
          )}
          <p className="text-[11.5px] tabular-nums text-muted-foreground">
            预计下载 {bytesShort(target.size)}
            {target.unpacked_bytes > 0 ? `，展开约 ${bytesShort(target.unpacked_bytes)}` : ''} · {target.asset_name}
          </p>
        </div>

        <ConfirmNotices
          s={s}
          target={target}
          candidate={candidate}
          pendingChanges={pendingChanges}
          hasUnsavedDraft={hasUnsavedDraft}
          cancelled={cancelled}
        />

        {target.notes.trim() && (
          <div className="space-y-1">
            <p className="text-[11.5px] font-medium text-fg-2">本次变更</p>
            <div className="max-h-44 overflow-y-auto whitespace-pre-wrap rounded-lg border border-line-2 bg-card-2 p-2.5 text-[12px] leading-relaxed text-fg-2 [overflow-wrap:anywhere]">
              {target.notes.trim()}
            </div>
          </div>
        )}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11.5px]">
          {releaseUrl && (
            <a
              href={releaseUrl}
              target="_blank"
              rel="noreferrer noopener"
              className="inline-flex items-center gap-1 text-primary underline-offset-4 hover:underline"
            >
              查看 GitHub Release
              <ExternalLink className="size-3" aria-hidden="true" />
            </a>
          )}
          {crossMinor(s.current, target.version) && (
            <a
              href="https://github.com/cytusc/tsui/releases"
              target="_blank"
              rel="noreferrer noopener"
              className="inline-flex items-center gap-1 text-primary underline-offset-4 hover:underline"
            >
              完整变更记录
              <ExternalLink className="size-3" aria-hidden="true" />
            </a>
          )}
        </div>
      </DialogBody>
      <DialogFooter>
        <Button size="sm" variant="ghost" onClick={closeDialog}>
          稍后再说
        </Button>
        <Button size="sm" disabled={blocked} onClick={() => void install(target.version)}>
          {mutating ? '正在开始…' : (
            <>
              <Download className="size-3.5" aria-hidden="true" />
              下载并更新
            </>
          )}
        </Button>
      </DialogFooter>
    </>
  )
}

function AlsoFailure({ task, current }: { task: UpdateTask; current: string }) {
  return (
    <div className="space-y-1 rounded-lg bg-destructive-soft px-2.5 py-2 text-[11.5px] leading-relaxed text-destructive [overflow-wrap:anywhere]">
      <p className="font-medium">更新未完成</p>
      <p>
        当前运行版本：v{current}。{task.stage ? `失败阶段：${task.stage}。` : ''}
      </p>
      {task.error && <p>原因：{task.error}</p>}
      {task.rollback === 'ok' ? (
        <p>已自动回滚并恢复旧版。</p>
      ) : task.rollback ? (
        <p>回滚结果：{task.rollback}；备份与恢复记录已保留，可查看 update-error.log。</p>
      ) : null}
    </div>
  )
}

function DonePanel() {
  const { snapshot } = useUpdate()
  const to = snapshot?.task?.to ?? ''
  return (
    <>
      <DialogHeader>
        <DialogTitle>更新完成</DialogTitle>
        <DialogDescription>已更新至 v{to}，页面即将刷新一次。</DialogDescription>
      </DialogHeader>
      <DialogBody>
        <div className="flex items-center justify-center gap-2 py-5 text-xs text-muted-foreground">
          <LoaderCircle className="size-4 animate-spin" />
          正在刷新页面…
        </div>
      </DialogBody>
    </>
  )
}

/** 版本详情弹窗（点击 TSUI 标识）与更新确认/进度弹窗（点击更新胶囊）。 */
export function UpdateDialog({ hasUnsavedDraft }: { hasUnsavedDraft: boolean }) {
  const update = useUpdate()
  const [clock, setClock] = useState(() => Date.now())
  const { dialog, closeDialog, snapshot } = update

  useEffect(() => {
    if (!dialog) return
    setClock(Date.now())
    const timer = window.setInterval(() => setClock(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [dialog])

  const activeTask = snapshot?.task && isActivePhase(snapshot.task.phase) ? snapshot.task : null
  const failedTask =
    snapshot?.task && snapshot.task.phase === 'failed' && snapshot.task.from === snapshot.current ? snapshot.task : null
  const done = dialog === 'update' && snapshot?.task?.phase === 'done' && !snapshot.candidate
  const hasUpdateContent = Boolean(activeTask || failedTask || snapshot?.candidate || snapshot?.task?.phase === 'cancelled')
  const mode = done ? 'done' : dialog === 'update' && hasUpdateContent ? 'update' : 'version'

  return (
    <Dialog
      open={dialog !== null}
      onOpenChange={(open) => {
        if (!open) closeDialog()
      }}
    >
      <DialogContent className={cn(mode !== 'version' && 'w-[min(480px,calc(100vw-32px))]')}>
        {mode === 'done' ? <DonePanel /> : mode === 'update' ? <UpdatePanel hasUnsavedDraft={hasUnsavedDraft} /> : <VersionPanel clock={clock} />}
      </DialogContent>
    </Dialog>
  )
}