<!-- SPDX-License-Identifier: Apache-2.0 -->
<!-- Copyright 2026 The RequestTailor Authors -->
<!-- Copyright 2026 The Tailor Kit Authors -->
<!-- Wave 14, strand F: the commit graph of the active collection's repository (all branches,
     remote branches, tags, HEAD) as coloured lanes (`--rt-lane-*`, `layout.ts`), virtualised
     (only the rows in view exist; pages of 2000 commits load while scrolling), with the commit
     details (`CommitDetails.svelte`) and context menus that open the wizards of strand G
     (`../wizards/open.ts`) and the compare and diff views.

     Keys (the list is a listbox): ↑/↓ or j/k move, PageUp/PageDown, Home/End, Enter goes to the
     changed files, Space marks the parent to compare with, the context-menu key or Shift+F10
     opens the menu, `/` searches (Enter/Shift+Enter: next/previous match, Escape: back to the
     list). Mod+click marks a second commit. Any repository: nothing here assumes the repository
     is a collection. Since tailor-kit 0.3 a dragged row or branch label can be dropped on a row
     or label when an extension offers something for it (`GitExtension.graphDrops`, `./drops.ts`):
     the choices open as a menu at the drop point. -->
<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from "svelte";

  import type { GitGraphCommit } from "../types";
  import type { GitActionTarget, GitHintTarget, GraphDragSource, GraphDropTarget } from "../extensions";
  import { extensionRangeActions } from "../extension-git";
  import { gitActionEntries, withRefActions } from "../extension-git";
  import { getGitExtensions } from "../host";
  import ExtensionActions from "../ExtensionActions.svelte";
  import ExtensionGitHint from "../ExtensionGitHint.svelte";
  import { getGitHost } from "../host";
  import { Button, EmptyState, IconButton, Menu, SegmentedControl, Skeleton, TextField, type MenuEntry } from "@tailor-kit/ui";
  import { getGitViews } from "../views.svelte";
  import { toMenu, type ActionHost } from "./actions";
  import CommitDetails from "./CommitDetails.svelte";
  import { dropEntries, dropKey, dropPosition, graphDropActions, type GraphDropRef } from "./drops";
  import { GraphData, type GraphScope } from "./graph.svelte";
  import GraphRow from "./GraphRow.svelte";
  import { vimKeys, type VimList } from "../keys";
  import { commitMenu, matches, refLabels, selectTarget, type GraphContext } from "./model";

  let {
    select,
    multi = false,
    details = true,
    dropLabels = false,
    onselect,
  }: {
    select?: string;
    /** Wave 8 (additive): Shift+click (or Shift+arrows) selects a range of commits; the actions of
     *  the extensions then see all of them (`GitActionTarget` `commits`, newest first). */
    multi?: boolean;
    /** Wave 8 (additive): `false` leaves out the details column; the product shows them elsewhere
     *  (`onselect` tells which commit is selected). */
    details?: boolean;
    /** Wave 8 (additive): the row a drop would land on names the action it would offer. */
    dropLabels?: boolean;
    onselect?: (commit: GitGraphCommit | null) => void;
  } = $props();

  const host = getGitHost();
  const views = getGitViews();
  const data = new GraphData(() => host.backend.git);

  /** Row height and lane width, px. */
  const ROW = 28;
  const LANE = 14;
  /** Lanes drawn at most; wider histories are cut at the right edge of the graph column. */
  const MAX_LANES = 16;
  const OVERSCAN = 4;
  /** Load the next page when this few rows are left below the view. */
  const AHEAD = 300;

  let scope = $state<GraphScope>("all");
  let selected = $state<string | null>(null);
  let base = $state<string | null>(null);
  let scrollTop = $state(0);
  let viewport = $state(600);
  let list = $state<HTMLElement>();
  let search = $state<HTMLInputElement>();
  let query = $state("");
  let menu = $state<{ items: MenuEntry[]; anchor: HTMLElement | { x: number; y: number }; label: string } | null>(null);
  let menuOpen = $state(false);
  let now = $state(Date.now());
  let notice = $state("");
  /** A commit row is being dragged (extensions' hints may offer what to do with it). */
  let dragging = $state(false);
  /** What is dragged (since tailor-kit 0.3: drops on rows and labels, `GitExtension.graphDrops`). */
  let dragSource: GraphDragSource | null = null;
  /** Where an accepted drop would land (the row's mark). */
  let dropAt = $state<{ oid: string; position: "above" | "below"; label: string } | null>(null);
  /** Where a Shift+click range starts (the last plain selection). */
  let anchor: string | null = null;
  let dropCache: { key: string; refs: GraphDropRef[] } | null = null;
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;

  const n = $derived(data.commits.length);
  const selectedIndex = $derived(selected ? (data.index.get(selected) ?? -1) : -1);
  const selectedCommit = $derived(selectedIndex >= 0 ? data.commits[selectedIndex]! : null);
  // Wave 16: actions of extensions on the two commits selected together (base and selection).
  const extensions = getGitExtensions();
  const rangeActions = $derived(
    base && selected && base !== selected
      ? extensionRangeActions(extensions, { owner: host.content?.activeOwner ?? null, from: base, to: selected, source: "graph" })
      : [],
  );
  const hintTarget = $derived<GitHintTarget>({
    place: "git",
    repository: host.activeRepository ?? "",
    view: "graph",
    selected: !selected ? 0 : base && base !== selected ? 2 : 1,
    dragging,
  });
  // The details pane follows the selection once it has been still for a moment: while a key is
  // held, only the highlighted row changes (the details of every commit passed would be
  // rendered and dropped again). The first commit shows at once.
  const DETAILS_DELAY = 120;
  let detailsOid = $state<string | null>(null);
  $effect(() => {
    const oid = selected;
    if (oid === detailsOid) return;
    if (detailsOid === null || !data.index.has(detailsOid)) {
      detailsOid = oid;
      return;
    }
    const t = setTimeout(() => (detailsOid = oid), DETAILS_DELAY);
    return () => clearTimeout(t);
  });
  const detailsCommit = $derived.by(() => {
    const i = detailsOid ? (data.index.get(detailsOid) ?? -1) : -1;
    return i >= 0 ? data.commits[i]! : null;
  });
  const baseCommit = $derived(base ? (data.commits[data.index.get(base) ?? -1] ?? null) : null);
  // The commits from the selection down to the marked one, newest first (`multi`).
  const rangeOids = $derived.by(() => {
    if (!multi || !base || !selected) return [] as string[];
    const a = selectedIndex;
    const b = data.index.get(base) ?? -1;
    if (a < 0 || b < 0) return [];
    return data.commits.slice(Math.min(a, b), Math.max(a, b) + 1).map((c) => c.oid);
  });
  const rangeSet = $derived(new Set(rangeOids));
  $effect(() => {
    if (onselect) onselect(detailsCommit);
    host.selected?.(detailsCommit);
  });
  onDestroy(() => host.selected?.(null));
  const ctx: GraphContext = $derived({ head: data.head, branch: data.branch });
  const lanes = $derived(Math.min(MAX_LANES, Math.max(2, data.maxWidth)));
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN));
  const last = $derived(Math.min(n, Math.ceil((scrollTop + viewport) / ROW) + OVERSCAN));
  // Rows are recycled: row `i` always lives in slot `i % pool`, so scrolling re-targets mounted
  // rows (props change) instead of destroying and mounting them. The pool is larger than the
  // window, so slots never collide; the array is in slot order, so the DOM never moves nodes.
  const pool = $derived(Math.ceil(viewport / ROW) + 2 * OVERSCAN + 8);
  const visible = $derived(
    Array.from({ length: Math.max(0, last - first) }, (_, k) => first + k).sort((a, b) => (a % pool) - (b % pool)),
  );
  const hits = $derived(query.trim() ? data.commits.flatMap((c, i) => (matches(c, data.byFull, query) ? [i] : [])) : []);
  const hitSet = $derived(new Set(hits));
  const hitPos = $derived(hits.indexOf(selectedIndex));
  const hexQuery = $derived(/^[0-9a-f]{4,40}$/i.test(query.trim()));

  const actions: ActionHost = {
    gitHost: host,
    views,
    reload: () => void reload(),
    select: (rev) => void goTo(rev),
    notify: (text) => {
      notice = text;
      clearTimeout(noticeTimer);
      noticeTimer = setTimeout(() => (notice = ""), 2500);
    },
  };

  async function reload(): Promise<void> {
    const keep = selected;
    await data.reload(scope);
    if (base && !data.index.has(base)) base = null;
    if (keep && data.index.has(keep)) return;
    selected = data.head && data.index.has(data.head) ? data.head : (data.commits[0]?.oid ?? null);
  }

  /** Selects `rev` (a commit id or prefix, or a ref name), loading pages until it is there. */
  async function goTo(rev: string, focus = true): Promise<boolean> {
    const target = selectTarget(rev, data.refs) ?? rev;
    const i = await data.find(target);
    if (i < 0) {
      actions.notify?.(`${rev} is not in this history`);
      return false;
    }
    selected = data.commits[i]!.oid;
    await tick();
    reveal(i, true);
    if (focus) list?.focus({ preventScroll: true });
    return true;
  }

  /** Scrolls row `i` into view (`center`: into the middle, for jumps). */
  function reveal(i: number, center = false) {
    if (!list) return;
    const top = i * ROW;
    if (center && (top < list.scrollTop || top + ROW > list.scrollTop + viewport)) {
      list.scrollTop = Math.max(0, top - viewport / 2 + ROW / 2);
    } else if (top < list.scrollTop) list.scrollTop = top;
    else if (top + ROW > list.scrollTop + viewport) list.scrollTop = top + ROW - viewport;
    scrollTop = list.scrollTop;
  }

  function move(to: number) {
    if (n === 0) return;
    const i = Math.max(0, Math.min(n - 1, to));
    selected = data.commits[i]!.oid;
    reveal(i);
    if (i > n - AHEAD) void data.loadMore();
  }

  // The active collection's repository: load again when it changes.
  let loadedFor: string | null | undefined;
  $effect(() => {
    const id = host.cacheScope;
    if (id === loadedFor) return;
    loadedFor = id;
    base = null;
    void (async () => {
      await data.reload(scope);
      if (select && (await goTo(select, false))) return;
      selected = data.head && data.index.has(data.head) ? data.head : (data.commits[0]?.oid ?? null);
    })();
  });

  // A reload of the host (after a Git action from anywhere: a drop, a dialog, undo) loads the
  // graph again, keeping the selection where it still exists.
  let reloadedAt: number | undefined;
  $effect(() => {
    const n = host.reloadCount;
    if (reloadedAt === undefined || n === reloadedAt) {
      reloadedAt = n;
      return;
    }
    reloadedAt = n;
    void untrack(() => reload());
  });

    // A new `select` while the view is open (a link from another view).
  let lastSelect: string | undefined | null = null;
  $effect(() => {
    const s = select;
    if (lastSelect === null || s === lastSelect) {
      lastSelect = s;
      return;
    }
    lastSelect = s;
    if (s && data.ready) void goTo(s, false);
  });

  $effect(() => {
    if (last > n - AHEAD && data.more && !data.loading) void data.loadMore();
  });

  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 60_000);
    return () => {
      clearInterval(t);
      clearTimeout(noticeTimer);
    };
  });

  function setScope(value: string) {
    scope = value as GraphScope;
    void reload();
  }

  function pick(i: number, e: MouseEvent) {
    const oid = data.commits[i]!.oid;
    list?.focus({ preventScroll: true });
    if (multi && e.shiftKey) {
      extendTo(i);
      return;
    }
    if (multi && !(e.metaKey || e.ctrlKey)) {
      anchor = oid;
      base = null;
    }
    if ((e.metaKey || e.ctrlKey) && selected && selected !== oid) {
      // The older of the two (further down) is where the comparison starts.
      if (i > selectedIndex) base = oid;
      else {
        base = selected;
        selected = oid;
      }
      return;
    }
    if (e.metaKey || e.ctrlKey) {
      base = null;
      return;
    }
    selected = oid;
  }

  /** Shift+click and Shift+arrows: the range from the anchor to row `i`. */
  function extendTo(i: number) {
    const from = anchor ?? selected;
    if (!from) return;
    anchor = from;
    const a = data.index.get(from) ?? -1;
    if (a < 0 || i < 0 || i >= n) return;
    if (a === i) {
      selected = from;
      base = null;
    } else {
      // The newer end is the selection, the older one the mark (as with Ctrl/Cmd+click).
      selected = data.commits[Math.min(a, i)]!.oid;
      base = data.commits[Math.max(a, i)]!.oid;
    }
    reveal(i);
    if (i > n - AHEAD) void data.loadMore();
  }

  function openMenu(commit: GitGraphCommit, anchor: HTMLElement | { x: number; y: number }) {
    const repository = host.activeRepository ?? "";
    const fail = (message: string) => host.notifyError(message);
    // The extensions' actions on this commit (or on the two marked commits) close the menu,
    // those on a branch or tag sit in that label's submenu.
    const target: GitActionTarget =
      multi && rangeOids.length > 1 && rangeSet.has(commit.oid)
        ? { kind: "commits", repository, commits: rangeOids }
        : base && base !== commit.oid && selected === commit.oid
          ? { kind: "commits", repository, commits: [commit.oid, base] }
          : { kind: "commit", repository, commit: commit.oid };
    const own = withRefActions(extensions, repository, toMenu(commitMenu(commit, refLabels(commit.refs, data.byFull), ctx), actions), fail);
    menu = { items: [...own, ...gitActionEntries(extensions, target, fail)], anchor, label: `Commit ${commit.oid.slice(0, 7)} actions` };
    menuOpen = true;
  }

  function rowMenu(i: number, e: MouseEvent) {
    e.preventDefault();
    const commit = data.commits[i]!;
    if (!(multi && rangeOids.length > 1 && rangeSet.has(commit.oid))) {
      selected = commit.oid;
      if (multi) {
        anchor = commit.oid;
        base = null;
      }
    }
    openMenu(commit, { x: e.clientX, y: e.clientY });
  }

  function onDragState(d: boolean, source?: GraphDragSource) {
    dragging = d;
    dragSource = d ? (source ?? null) : null;
    if (!d) {
      dropAt = null;
      dropCache = null;
    }
  }

  /** The drop `e` would make, if it is over a row and the drag started in this graph. */
  function dropTarget(e: DragEvent): GraphDropTarget | null {
    if (!dragSource) return null;
    const el = e.target as HTMLElement | null;
    const row = el?.closest?.<HTMLElement>("[data-oid]");
    const oid = row?.dataset.oid;
    if (!row || !oid) return null;
    const commit = data.commits[data.index.get(oid) ?? -1];
    if (!commit) return null;
    const label = el?.closest?.<HTMLElement>("[data-ref]");
    const rect = row.getBoundingClientRect();
    return {
      repository: host.activeRepository ?? "",
      source: dragSource,
      commit: oid,
      refs: commit.refs ?? [],
      ref: label?.dataset.ref,
      position: dropPosition(e.clientY, rect.top, rect.height || ROW),
    };
  }

  function dropChoices(t: GraphDropTarget): GraphDropRef[] {
    const key = dropKey(t);
    if (dropCache?.key !== key) dropCache = { key, refs: graphDropActions(extensions, t) };
    return dropCache.refs;
  }

  function onDragOver(e: DragEvent) {
    const t = dropTarget(e);
    if (!t || dropChoices(t).length === 0) {
      if (dropAt) dropAt = null;
      return;
    }
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    const first = dropChoices(t)[0]?.action.label ?? "";
    const label = dropLabels ? (dropChoices(t).length > 1 ? `${first} (+${dropChoices(t).length - 1})` : first) : "";
    if (dropAt?.oid !== t.commit || dropAt.position !== t.position || dropAt.label !== label) dropAt = { oid: t.commit, position: t.position, label };
  }

  function onDrop(e: DragEvent) {
    const t = dropTarget(e);
    const choices = t ? dropChoices(t) : [];
    dropAt = null;
    if (!t || choices.length === 0) return;
    e.preventDefault();
    menu = { items: dropEntries(choices, (m) => host.notifyError(m)), anchor: { x: e.clientX, y: e.clientY }, label: "What to do with the drop" };
    menuOpen = true;
  }

  function rowElement(i: number): HTMLElement | null {
    const oid = data.commits[i]?.oid;
    return oid ? (list?.querySelector<HTMLElement>(`[data-oid="${oid}"]`) ?? null) : null;
  }

  function onListKey(e: KeyboardEvent) {
    const page = Math.max(1, Math.floor(viewport / ROW) - 1);
    const i = selectedIndex;
    switch (e.key) {
      case "ArrowDown":
      case "j":
        if (multi && e.shiftKey && e.key === "ArrowDown") extendTo(Math.min(n - 1, ((data.index.get(base ?? "") ?? i) > i ? (data.index.get(base ?? "") ?? i) : i) + 1));
        else move(i + 1);
        break;
      case "ArrowUp":
      case "k":
        if (multi && e.shiftKey && e.key === "ArrowUp") extendTo(Math.max(0, Math.min(i, data.index.get(base ?? "") ?? i) - 1));
        else move(i < 0 ? 0 : i - 1);
        break;
      case "PageDown":
        move(i + page);
        break;
      case "PageUp":
        move(i - page);
        break;
      case "Home":
        move(0);
        break;
      case "End":
        move(n - 1);
        break;
      case " ":
        if (!selectedCommit) return;
        // Space compares with the parent (marks it as the start); again: off.
        base = base ? null : (selectedCommit.parents[0] ?? null);
        break;
      case "Enter": {
        const file = document.querySelector<HTMLElement>('[data-testid="graph-files"] [aria-selected="true"]');
        if (!file) return;
        file.focus();
        break;
      }
      case "Escape":
        if (!base) return;
        base = null;
        break;
      case "ContextMenu":
        if (!selectedCommit) return;
        openMenu(selectedCommit, rowElement(selectedIndex) ?? list!);
        break;
      case "F10":
        if (!e.shiftKey || !selectedCommit) return;
        openMenu(selectedCommit, rowElement(selectedIndex) ?? list!);
        break;
      default:
        return;
    }
    e.preventDefault();
  }

  const vimList: VimList = {
    count: () => n,
    index: () => selectedIndex,
    select: (i) => move(i),
    page: () => Math.max(1, Math.floor(viewport / ROW) - 1),
    find: () => {
      if (!search) return false;
      search.focus();
      search.select();
      return true;
    },
    repeat: (dir) => {
      if (hits.length === 0) return false;
      jumpHit(dir);
      return true;
    },
  };

  function onViewKey(e: KeyboardEvent) {
    if (e.key !== "/" || e.defaultPrevented) return;
    const t = e.target as HTMLElement | null;
    if (t?.closest("input, textarea, [contenteditable='true']")) return;
    e.preventDefault();
    search?.focus();
    search?.select();
  }

  function jumpHit(step: 1 | -1) {
    if (hits.length === 0) return;
    let k: number;
    if (hitPos >= 0) k = (hitPos + step + hits.length) % hits.length;
    else if (step > 0) k = Math.max(0, hits.findIndex((h) => h > selectedIndex));
    else {
      let below = -1;
      for (let j = hits.length - 1; j >= 0 && below < 0; j--) if (hits[j]! < selectedIndex) below = j;
      k = below >= 0 ? below : hits.length - 1;
    }
    const i = hits[k]!;
    selected = data.commits[i]!.oid;
    reveal(i, true);
  }

  async function onSearchKey(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      if (hits.length > 0) jumpHit(e.shiftKey ? -1 : 1);
      else if (hexQuery) await goTo(query.trim().toLowerCase(), false);
    } else if (e.key === "Escape") {
      e.preventDefault();
      query = "";
      list?.focus({ preventScroll: true });
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      list?.focus({ preventScroll: true });
    }
  }

  function onSearchInput() {
    // Jump to the first match from the selection on, as you type.
    if (hits.length === 0 || hitSet.has(selectedIndex)) return;
    const i = hits.find((h) => h >= selectedIndex) ?? hits[0]!;
    selected = data.commits[i]!.oid;
    reveal(i, true);
  }

  const searchStatus = $derived.by(() => {
    if (!query.trim()) return "";
    if (hits.length === 0) return hexQuery && data.more ? "Enter: look further" : "No match";
    return `${hitPos >= 0 ? hitPos + 1 : "–"} of ${hits.length}${data.more ? "+" : ""}`;
  });
  const countText = $derived(n === 0 ? "" : `${n.toLocaleString("en-US")}${data.more ? "+" : ""} commit${n === 1 && !data.more ? "" : "s"}`);
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="graph-view" data-testid="git-graph" data-select={select ?? null} onkeydown={onViewKey}>
  <ExtensionGitHint target={hintTarget} />
  <div class="toolbar">
    <div class="search">
      <TextField
        size="sm"
        icon="search"
        placeholder="Search message, author, id or branch"
        aria-label="Search the history"
        bind:value={query}
        bind:element={search}
        oninput={onSearchInput}
        onkeydown={onSearchKey}
        data-testid="graph-search"
      >
        {#snippet trailing()}
          {#if searchStatus}<span class="hits" data-testid="graph-search-status" aria-live="polite">{searchStatus}</span>{/if}
        {/snippet}
      </TextField>
    </div>
    <IconButton icon="chevron-up" size="sm" label="Previous match" shortcut="Shift+Enter" disabled={hits.length === 0} onclick={() => jumpHit(-1)} />
    <IconButton icon="chevron-down" size="sm" label="Next match" shortcut="Enter" disabled={hits.length === 0} onclick={() => jumpHit(1)} />
    <Button size="sm" variant="ghost" icon="search" data-testid="graph-search-all" onclick={() => views.open({ kind: "search", query: query.trim() ? { message: query.trim() } : undefined })}>Search all history</Button>
    <span class="spacer"></span>
    {#if notice}<span class="notice" role="status" data-testid="graph-notice">{notice}</span>{/if}
    <ExtensionActions actions={rangeActions} label="Range actions" />
    <span class="count" data-testid="graph-count">{countText}</span>
    <SegmentedControl
      size="sm"
      label="Which branches"
      value={scope}
      onchange={setScope}
      options={[
        { value: "all", label: "All branches" },
        { value: "current", label: "Current" },
      ]}
      data-testid="graph-scope"
    />
    <IconButton icon="sync" size="sm" label="Reload the history" disabled={data.loading} onclick={() => void reload()} data-testid="graph-reload" />
  </div>

  {#if !data.ready}
    <div class="skeleton" aria-busy="true">
      {#each Array.from({ length: 12 }, (_, i) => i) as i (i)}
        <div class="skeleton-row"><Skeleton circle width="10px" height="10px" /><Skeleton width="{40 + ((i * 37) % 45)}%" height="10px" /></div>
      {/each}
    </div>
  {:else if data.error && n === 0}
    <EmptyState
      icon="history"
      title="No history to show"
      text="This folder is not in a Git repository, or the repository cannot be read. Start one from the Git panel, then its history shows here."
      data-testid="graph-empty"
    >
      <p class="detail">{data.error}</p>
    </EmptyState>
  {:else if n === 0}
    <EmptyState icon="commit" title="No commits yet" text="Commit your first change and it appears here, with every branch and tag that follows." data-testid="graph-empty" />
  {:else}
    <div class="body" class:no-details={!details}>
      <div class="list-pane" style:--graph-w="{Math.max(52, lanes * LANE + 6)}px">
        <div class="columns" aria-hidden="true">
          <span>Graph</span><span>Message</span><span class="c-author">Author</span><span class="c-date">Date</span><span class="c-sha">Commit</span>
        </div>
        <div
          class="graph-list"
          role="listbox"
          tabindex="0"
          aria-label="Commits, newest first"
          aria-activedescendant={selected && selectedIndex >= first && selectedIndex < last ? `graph-row-${selected}` : undefined}
          data-testid="graph-list"
          bind:this={list}
          bind:clientHeight={viewport}
          onscroll={() => (scrollTop = list?.scrollTop ?? 0)}
          use:vimKeys={() => (host.keyboard?.vim ? vimList : null)}
          onkeydown={onListKey}
          ondragover={onDragOver}
          ondragleave={(e) => {
            if (!list?.contains(e.relatedTarget as Node | null)) dropAt = null;
          }}
          ondrop={onDrop}
        >
          <div class="spacer-rows" style:height="{n * ROW}px">
            {#each visible as i (i % pool)}
              {@const commit = data.commits[i]!}
              <GraphRow
                id="graph-row-{commit.oid}"
                position={i + 1}
                total={n}
                {commit}
                row={data.rows[i]!}
                labels={refLabels(commit.refs, data.byFull)}
                top={i * ROW}
                height={ROW}
                lane={LANE}
                {lanes}
                selected={commit.oid === selected}
                marked={multi ? rangeSet.has(commit.oid) && commit.oid !== selected : commit.oid === base}
                match={hitSet.has(i)}
                head={commit.oid === data.head}
                {now}
                onpick={(e) => pick(i, e)}
                onmenu={(e) => rowMenu(i, e)}
                ondragstate={onDragState}
                drop={dropAt?.oid === commit.oid ? dropAt.position : null}
                dropLabel={dropAt?.oid === commit.oid ? dropAt.label : ""}
              />
            {/each}
          </div>
          {#if data.loading && data.more}<div class="loading-more" style:top="{n * ROW}px">Loading more…</div>{/if}
        </div>
      </div>
      {#if details}
      <aside class="details-pane">
        {#if detailsCommit}
          <CommitDetails commit={detailsCommit} base={baseCommit} byFull={data.byFull} {ctx} {actions} {now} onclearbase={() => (base = null)} />
        {:else}
          <EmptyState size="sm" icon="commit" title="Pick a commit" text="Its message, author and changed files show here." />
        {/if}
      </aside>
      {/if}
    </div>
  {/if}
</div>

{#if menu}
  <Menu items={menu.items} anchor={menu.anchor} label={menu.label} bind:open={menuOpen} onclose={() => (menu = null)} />
{/if}

<style>
  .graph-view {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
    container: graph-view / inline-size;
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: var(--rt-space-3);
    flex: none;
    padding: var(--rt-space-4) var(--rt-space-6);
    border-bottom: 1px solid var(--rt-border);
    min-width: 0;
  }
  .search {
    flex: 0 1 360px;
    min-width: 160px;
  }
  .hits {
    color: var(--rt-fg-muted);
    font: var(--rt-font-caption);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .spacer {
    flex: 1;
  }
  .count,
  .notice {
    color: var(--rt-fg-muted);
    font: var(--rt-font-small);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .notice {
    color: var(--rt-ok-fg);
  }
  .body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(320px, 38%);
  }
  .body.no-details {
    grid-template-columns: minmax(0, 1fr);
  }
  .list-pane {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    container: graph-list / inline-size;
    --author-w: 160px;
    --date-w: 104px;
    --sha-w: 64px;
  }
  .columns {
    display: grid;
    grid-template-columns: var(--graph-w) minmax(0, 1fr) var(--author-w) var(--date-w) var(--sha-w);
    gap: var(--rt-space-4);
    flex: none;
    padding-right: var(--rt-space-5);
    height: var(--rt-control-sm);
    align-items: center;
    border-bottom: 1px solid var(--rt-border);
    color: var(--rt-fg-muted);
    font: var(--rt-font-caption);
    font-weight: var(--rt-weight-semibold);
    background: var(--rt-surface-sunken);
  }
  .columns span:first-child {
    padding-left: var(--rt-space-4);
    overflow: hidden;
  }
  .c-date {
    text-align: right;
  }
  .graph-list {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    outline: none;
  }
  .spacer-rows {
    position: relative;
  }
  .loading-more {
    position: absolute;
    left: 0;
    right: 0;
    padding: var(--rt-space-4);
    text-align: center;
    color: var(--rt-fg-muted);
    font: var(--rt-font-small);
  }
  .details-pane {
    min-width: 0;
    min-height: 0;
    overflow: auto;
    border-left: 1px solid var(--rt-border);
    background: var(--rt-surface-1);
  }
  .skeleton {
    display: flex;
    flex-direction: column;
    gap: var(--rt-space-5);
    padding: var(--rt-space-6);
  }
  .skeleton-row {
    display: flex;
    align-items: center;
    gap: var(--rt-space-5);
  }
  .detail {
    margin: 0;
    color: var(--rt-fg-muted);
    font: var(--rt-font-caption);
    font-family: var(--rt-font-mono);
  }
  @container graph-list (max-width: 680px) {
    .columns,
    .graph-list {
      --author-w: 18px;
      --date-w: 96px;
    }
    .c-author {
      visibility: hidden;
    }
  }
  @container graph-list (max-width: 520px) {
    .columns,
    .graph-list {
      --date-w: 84px;
      --sha-w: 0px;
    }
    .c-sha {
      visibility: hidden;
    }
  }
  @container graph-view (max-width: 980px) {
    .body {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: minmax(0, 1fr) minmax(0, 1fr);
    }
    .details-pane {
      border-left: 0;
      border-top: 1px solid var(--rt-border);
    }
    .count {
      display: none;
    }
  }
</style>
