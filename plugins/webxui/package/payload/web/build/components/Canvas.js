import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

import {
	drawScene,
	edgeAtPoint,
	edgeEndpoints,
	edgeLabelPoint,
	edgePath,
	fitViewport,
	minimapLayout,
	snapDelta,
	normalizeEdges,
	normalizeNodes,
	normalizeScene,
	nudgeNodes,
	sameEdge,
	zoomAt
} from "./canvas-scene.js";

import { removeEdge, reconnectEdge } from "./canvas-edges.js";
import { FALLBACK_ICON_PATHS, ICON_PATHS } from "./icon-paths.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'scene',
	'nodes',
	'edges',
	'viewport',
	'selected',
	'selectedIds',
	'selectedEdge',
	'snap',
	'minimap',
	'grid',
	'minZoom',
	'maxZoom',
	'background',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'style',
	'a11y',
	'actions'
]);

var root = $.from_svg(`<text class="wx-diagram-edge-label svelte-1spi8p0" text-anchor="middle" dominant-baseline="central"> </text>`);
var root_1 = $.from_svg(`<path></path><!>`, 1);
var root_2 = $.from_svg(`<path class="wx-diagram-edge is-draft svelte-1spi8p0" data-edge-draft=""></path>`);
var root_3 = $.from_svg(`<path class="wx-diagram-edge is-draft svelte-1spi8p0" data-edge-reconnect-draft=""></path>`);
var root_4 = $.from_svg(`<line class="wx-diagram-guide svelte-1spi8p0"></line>`);
var root_5 = $.from_svg(`<path></path>`);
var root_6 = $.from_svg(`<svg class="wx-diagram-status-icon svelte-1spi8p0" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"></svg>`);
var root_7 = $.from_svg(`<svg class="wx-diagram-node-icon svelte-1spi8p0" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"></svg>`);
var root_8 = $.from_html(`<span class="wx-diagram-node-overline svelte-1spi8p0"> </span>`);
var root_9 = $.from_html(`<span class="wx-diagram-node-subtitle svelte-1spi8p0"> </span>`);
var root_10 = $.from_html(`<button type="button"><span class="wx-diagram-status svelte-1spi8p0" data-status-dot="" aria-hidden="true"></span> <!> <!> <span class="wx-diagram-node-text svelte-1spi8p0"><!> <span class="wx-diagram-node-label svelte-1spi8p0"> </span> <!></span> <span class="wx-diagram-port is-in is-left svelte-1spi8p0" data-port="in" data-port-side="left" aria-hidden="true"></span> <span class="wx-diagram-port is-in is-top svelte-1spi8p0" data-port="in" data-port-side="top" aria-hidden="true"></span> <span class="wx-diagram-port is-out is-right svelte-1spi8p0" data-port="out" data-port-side="right" aria-hidden="true"></span> <span class="wx-diagram-port is-out is-bottom svelte-1spi8p0" data-port="out" data-port-side="bottom" aria-hidden="true"></span></button>`);
var root_11 = $.from_html(`<button type="button" class="wx-diagram-node-tool svelte-1spi8p0"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" class="svelte-1spi8p0"></svg></button>`);
var root_12 = $.from_html(`<div class="wx-diagram-node-tools svelte-1spi8p0"></div>`);
var root_13 = $.from_html(`<button type="button" class="wx-diagram-edge-handle svelte-1spi8p0" data-edge-handle="from" aria-label="重连连线起点"></button> <button type="button" class="wx-diagram-edge-handle svelte-1spi8p0" data-edge-handle="to" aria-label="重连连线终点"></button>`, 1);
var root_14 = $.from_html(`<div class="wx-diagram-marquee svelte-1spi8p0" data-marquee=""></div>`);
var root_15 = $.from_svg(`<rect class="wx-minimap-node svelte-1spi8p0" rx="2"></rect>`);
var root_16 = $.from_svg(`<svg class="wx-diagram-minimap svelte-1spi8p0" data-minimap="" role="application" aria-label="缩略图导航" tabindex="-1"><!><rect class="wx-minimap-viewport svelte-1spi8p0" data-minimap-viewport="" rx="2"></rect></svg>`);
var root_17 = $.from_html(`<div><div class="wx-diagram-layer svelte-1spi8p0" data-diagram-layer=""><svg class="wx-diagram-edges svelte-1spi8p0" width="4000" height="4000" aria-hidden="true"><!><!><!><!></svg> <!> <!> <!> <!></div> <!></div>`);
var root_18 = $.from_html(`<canvas></canvas>`);

export default function Canvas($$anchor, $$props) {
	$.push($$props, true);

	let scene = $.prop($$props, 'scene', 19, () => []),
		nodes = $.prop($$props, 'nodes', 31, () => $.proxy([])),
		edges = $.prop($$props, 'edges', 31, () => $.proxy([])),
		viewport = $.prop($$props, 'viewport', 31, () => $.proxy({ x: 0, y: 0, zoom: 1 })),
		selected = $.prop($$props, 'selected', 15, null),
		selectedIds = $.prop($$props, 'selectedIds', 31, () => $.proxy([])),
		selectedEdge = $.prop($$props, 'selectedEdge', 15, null),
		snap = $.prop($$props, 'snap', 3, true),
		minimap = $.prop($$props, 'minimap', 3, true),
		grid = $.prop($$props, 'grid', 3, true),
		minZoom = $.prop($$props, 'minZoom', 3, 0.25),
		maxZoom = $.prop($$props, 'maxZoom', 3, 2.5),
		rest = $.rest_props($$props, rest_excludes);

	/** 静态场景：rect/line/circle/text 的 JSON 数组（nodes 为空时使用）。 */
	/** 工作流节点：`{ id, x, y, label?, kind?, width?, height? }[]`。 */
	/** 连线：`{ from, to, label? }[]`。 */
	/** 视口平移/缩放；bindable，拖拽与滚轮会写回。 */
	/** 主选中节点 id；bindable，向后兼容单选用法。 */
	/** 多选节点 id；bindable。Shift/Ctrl/Cmd 点选与框选写入这里。 */
	/** 选中的连线 `{ from, to }`；bindable。点边选中，Delete 删除，拖端点重连。 */
	/** 显示点阵背景。 */
	/** 组件事件/配置型 action；事件会带 payload（例如 nodeTool 的 { nodeId, tool }）。 */
	const shapes = $.derived(() => normalizeScene(scene()));

	const diagramNodes = $.derived(() => normalizeNodes(nodes()));
	const diagramEdges = $.derived(() => normalizeEdges(edges()));
	const nodeById = $.derived(() => new Map($.get(diagramNodes).map((node) => [node.id, node])));
	const isDiagram = $.derived(() => $.get(diagramNodes).length > 0);
	let canvasElement = $.state(void 0);
	let frame = $.state(void 0);

	// 静态画布默认 320×200；工作流模式不套默认宽高，让容器自己撑开。
	const boxWidth = $.derived(() => $.get(isDiagram) ? $$props.width : $$props.width ?? 320);

	const boxHeight = $.derived(() => $.get(isDiagram) ? $$props.height : $$props.height ?? 200);

	const inlineStyle = $.derived(() => joinDeclarations(styleDeclarationsOf($$props.style), boxStyleOf({
		width: $.get(boxWidth),
		height: $.get(boxHeight),
		minWidth: $$props.minWidth,
		minHeight: $$props.minHeight,
		maxWidth: $$props.maxWidth,
		maxHeight: $$props.maxHeight
	})));

	// 静态场景绘制：DPR 缩放 + 重绘；没有 2D context 时跳过。
	$.user_effect(() => {
		const canvas = $.get(canvasElement);

		if (canvas === undefined) return;

		const paint = () => {
			const ctx = canvas.getContext("2d");

			if (ctx === null) return;

			const ratio = typeof window === "undefined" ? 1 : window.devicePixelRatio || 1;
			const cssWidth = canvas.clientWidth > 0 ? canvas.clientWidth : $$props.width ?? 320;
			const cssHeight = canvas.clientHeight > 0 ? canvas.clientHeight : $$props.height ?? 200;

			canvas.width = Math.max(1, Math.round(cssWidth * ratio));
			canvas.height = Math.max(1, Math.round(cssHeight * ratio));
			ctx.setTransform(ratio, 0, 0, ratio, 0, 0);

			drawScene(ctx, $.get(shapes), {
				width: cssWidth,
				height: cssHeight,
				background: $$props.background
			});
		};

		paint();

		if (typeof ResizeObserver === "undefined") return;

		const observer = new ResizeObserver(paint);

		observer.observe(canvas);

		return () => observer.disconnect();
	});

	// ── 工作流交互 ────────────────────────────────────────────────────────────
	/** 从输出端口拖线建边的草稿：起点节点、起点在右侧还是底部、当前世界坐标。 */
	let connect = $.state(null);

	/** 重连草稿：固定一端，另一端跟着指针。 */
	let reconnect = $.state(null);

	/** 并集模式下的基础选择；替换模式为空。 */
	/** 拖动吸附产生的对齐参考线（世界坐标）。 */
	let guides = $.state($.proxy([]));

	let frameSize = $.state($.proxy({ width: 1, height: 1 }));

	// 记录容器尺寸：fit / 缩略图都要用。
	$.user_effect(() => {
		const element = $.get(frame);

		if (element === undefined) return;

		const measure = () => {
			$.set(
				frameSize,
				{
					width: Math.max(1, element.clientWidth),
					height: Math.max(1, element.clientHeight)
				},
				true
			);
		};

		measure();

		if (typeof ResizeObserver === "undefined") return;

		const observer = new ResizeObserver(measure);

		observer.observe(element);

		return () => observer.disconnect();
	});

	let drag = null;

	/** 框选矩形（世界坐标）；只在 Shift+空白拖拽时非空。 */
	let marquee = $.state(null);

	function effectiveSelection() {
		return selectedIds().length > 0
			? selectedIds()
			: selected() === null ? [] : [selected()];
	}

	function isNodeSelected(nodeId) {
		return selectedIds().includes(nodeId) || selected() === nodeId;
	}

	/** 选中的边（按 from/to 匹配现有边）；边被删或端点丢失时视作未选中。 */
	const activeEdge = $.derived(() => $.get(diagramEdges).find((edge) => sameEdge(edge, selectedEdge())) ?? null);

	function isEdgeSelected(edge) {
		return sameEdge($.get(activeEdge), edge);
	}

	/** 选中节点的悬浮工具条（工具 id 即图标名；点击发 nodeTool 事件）。 */
	const toolbarNode = $.derived(() => selected() === null ? null : $.get(nodeById).get(selected()) ?? null);

	function selectOnly(nodeId) {
		selectedIds([nodeId]);
		selected(nodeId);
	}

	/** Shift/Ctrl/Cmd 切换；加入时成为主选择，移除时主选择回落到剩余第一个。 */
	function toggleNodeSelection(nodeId) {
		const current = effectiveSelection();

		if (current.includes(nodeId)) {
			const next = current.filter((id) => id !== nodeId);

			selectedIds(next);

			if (selected() === nodeId) selected(next[0] ?? null);

			return;
		}

		selectedIds([...current, nodeId]);
		selected(nodeId);
	}

	function rectBetween(start, end) {
		return {
			x: Math.min(start.x, end.x),
			y: Math.min(start.y, end.y),
			width: Math.abs(end.x - start.x),
			height: Math.abs(end.y - start.y)
		};
	}

	function nodeInRect(node, rect) {
		return node.x < rect.x + rect.width && node.x + node.width > rect.x && node.y < rect.y + rect.height && node.y + node.height > rect.y;
	}

	/** pointerdown 的 preventDefault 会阻止默认聚焦，这里显式聚焦让 Delete 收到键盘事件。 */
	function focusFrame() {
		$.get(frame)?.focus({ preventScroll: true });
	}

	function zoomTo(factor, clientX, clientY) {
		if ($.get(frame) === undefined) return;

		const rect = $.get(frame).getBoundingClientRect();

		viewport(zoomAt(viewport(), { x: clientX - rect.left, y: clientY - rect.top }, factor, minZoom(), maxZoom()));
		$$props.actions?.viewportChange?.();
	}

	function worldPoint(event) {
		if ($.get(frame) === undefined) return { x: 0, y: 0 };

		const rect = $.get(frame).getBoundingClientRect();
		const zoom = viewport().zoom === 0 ? 1 : viewport().zoom;

		return {
			x: (event.clientX - rect.left - viewport().x) / zoom,
			y: (event.clientY - rect.top - viewport().y) / zoom
		};
	}

	/**
	 * 一次窗口级拖拽的监听组合。pointerup 与 pointercancel 都收尾：触控滚动、
	 * 浏览器手势或 esc 抢走指针时，没有 cancel 分支就会留下“永远在拖”的状态。
	 */
	function trackPointer(onMove, onEnd) {
		window.addEventListener("pointermove", onMove);
		window.addEventListener("pointerup", onEnd, { once: true });
		window.addEventListener("pointercancel", onEnd, { once: true });
	}

	function untrackPointer(onMove, onEnd) {
		window.removeEventListener("pointermove", onMove);
		window.removeEventListener("pointerup", onEnd);
		window.removeEventListener("pointercancel", onEnd);
	}

	function startConnect(event, nodeId, side) {
		if (event.button !== 0) return;

		event.preventDefault();
		event.stopPropagation();
		$.set(connect, { from: nodeId, side, ...worldPoint(event) }, true);
		trackPointer(onConnectMove, onConnectEnd);
	}

	function onConnectMove(event) {
		if ($.get(connect) === null) return;

		$.set(connect, { ...$.get(connect), ...worldPoint(event) }, true);
	}

	function onConnectEnd(event) {
		untrackPointer(onConnectMove, onConnectEnd);

		const draft = $.get(connect);

		$.set(connect, null);

		// pointercancel：指针被系统接管，丢掉草稿，不建边。
		if (draft === null || event.type === "pointercancel") return;

		const target = event.target?.closest?.("[data-node-id]");
		const to = target?.getAttribute("data-node-id") ?? null;

		if (to === null || to === draft.from) return;
		if (!$.get(diagramNodes).some((node) => node.id === to)) return;

		// 同一对节点只保留一条边。
		const exists = $.get(diagramEdges).some((edge) => edge.from === draft.from && edge.to === to);

		if (!exists) {
			edges([...edges(), { from: draft.from, to }]);
			$$props.actions?.connect?.();
		}
	}

	/** 点选中边：节点选择被清空（节点单选/多选与边单选互斥）。 */
	function selectEdge(edge) {
		selectedEdge({ from: edge.from, to: edge.to });
		selected(null);
		selectedIds([]);
		focusFrame();
		$$props.actions?.edgeClick?.();
	}

	/** Delete：边由组件自己删（edges 是 bindable），节点交给宿主的 deleteSelected。 */
	function deleteActiveEdge() {
		const edge = $.get(activeEdge);

		if (edge === null) return;

		edges(removeEdge(edges(), edge));
		selectedEdge(null);
		$$props.actions?.edgeDelete?.();
	}

	function startReconnect(event, edge, end) {
		if (event.button !== 0) return;

		event.preventDefault();
		event.stopPropagation();
		focusFrame();
		$.set(reconnect, { edge, end, ...worldPoint(event) }, true);
		trackPointer(onReconnectMove, onReconnectEnd);
	}

	function onReconnectMove(event) {
		if ($.get(reconnect) === null) return;

		$.set(reconnect, { ...$.get(reconnect), ...worldPoint(event) }, true);
	}

	function onReconnectEnd(event) {
		untrackPointer(onReconnectMove, onReconnectEnd);

		const draft = $.get(reconnect);

		$.set(reconnect, null);

		if (draft === null || event.type === "pointercancel") return;

		const target = event.target?.closest?.("[data-node-id]");
		const targetId = target?.getAttribute("data-node-id") ?? null;

		if (targetId !== null) commitReconnect(draft.edge, draft.end, targetId);
	}

	/** 重连只改一个端点；自环与重复边由纯函数拒绝（与 normalizeEdges 同一口径）。 */
	function commitReconnect(edge, end, targetId) {
		const result = reconnectEdge(edges(), edge, end, targetId);

		if (result === null) return;

		edges(result.edges);
		selectedEdge(result.next);
		$$props.actions?.edgeReconnect?.();
	}

	/** 缩略图拖动：布局与元素位置在按下时冻结，之后每次移动只换算世界坐标。 */
	let minimapDrag = null;

	const MINIMAP_DRAG_THRESHOLD = 3;

	function centerFromMinimap(clientX, clientY) {
		const current = minimapDrag;

		if (current === null) return;

		const { layout } = current;
		const worldX = layout.worldLeft + (clientX - current.left - layout.offsetX) / layout.scale;
		const worldY = layout.worldTop + (clientY - current.top - layout.offsetY) / layout.scale;

		viewport({
			...viewport(),
			x: $.get(frameSize).width / 2 - worldX * viewport().zoom,
			y: $.get(frameSize).height / 2 - worldY * viewport().zoom
		});
	}

	function handleMinimap(event) {
		if (event.button !== 0 || $.get(frame) === undefined || $.get(diagramNodes).length === 0) return;

		const target = event.currentTarget;

		if (target === null) return;

		event.preventDefault();
		event.stopPropagation();

		const rect = target.getBoundingClientRect();

		minimapDrag = {
			layout: minimapLayout($.get(diagramNodes), viewport(), $.get(frameSize)),
			left: rect.left,
			top: rect.top,
			startX: event.clientX,
			startY: event.clientY,
			moved: false
		};

		centerFromMinimap(event.clientX, event.clientY);
		$$props.actions?.viewportChange?.();
		trackPointer(onMinimapMove, onMinimapEnd);
	}

	function onMinimapMove(event) {
		const current = minimapDrag;

		if (current === null) return;

		if (Math.abs(event.clientX - current.startX) + Math.abs(event.clientY - current.startY) > MINIMAP_DRAG_THRESHOLD) {
			current.moved = true;
		}

		centerFromMinimap(event.clientX, event.clientY);
	}

	function onMinimapEnd(event) {
		untrackPointer(onMinimapMove, onMinimapEnd);

		const current = minimapDrag;

		minimapDrag = null;

		if (current === null || event.type === "pointercancel") return;

		// 点击已在 pointerdown 通知过；拖动结束再通知一次最终视口。
		if (current.moved) $$props.actions?.viewportChange?.();
	}

	function handleWheel(event) {
		if (!$.get(isDiagram)) return;

		event.preventDefault();
		zoomTo(event.deltaY < 0 ? 1.1 : 1 / 1.1, event.clientX, event.clientY);
	}

	function startNodeDrag(event, nodeId) {
		if (event.button !== 0) return;

		const node = $.get(nodeById).get(nodeId);

		if (node === undefined) return;

		event.preventDefault();
		event.stopPropagation();
		focusFrame();
		selectedEdge(null);

		const modifier = event.shiftKey || event.ctrlKey || event.metaKey;
		let collapseOnClick = false;

		if (modifier) {
			toggleNodeSelection(nodeId);
		} else if (isNodeSelected(nodeId)) {
			// 已选中：保留多选以便一起拖，真的只是单击时在 pointerup 收敛为单选。
			collapseOnClick = effectiveSelection().length > 1;
		} else {
			selectOnly(nodeId);
		}

		const origins = new Map();

		if (isNodeSelected(nodeId)) {
			for (const id of effectiveSelection()) {
				const selectedNode = $.get(nodeById).get(id);

				if (selectedNode !== undefined) origins.set(id, { x: selectedNode.x, y: selectedNode.y });
			}
		}

		if (!origins.has(nodeId)) origins.set(nodeId, { x: node.x, y: node.y });

		drag = {
			kind: "node",
			nodeId,
			startX: event.clientX,
			startY: event.clientY,
			origins,
			collapseOnClick,
			moved: false
		};

		trackPointer(onDragMove, onDragEnd);
	}

	function startPan(event) {
		if (event.button !== 0 || event.target !== $.get(frame)) return;

		event.preventDefault();
		focusFrame();
		selectedEdge(null);

		if (event.shiftKey) {
			// Shift+空白：框选。默认与已有选择并集；加 Ctrl/Cmd 则替换（先清空）。
			const additive = !(event.ctrlKey || event.metaKey);

			const start = worldPoint(event);

			drag = {
				kind: "marquee",
				startX: start.x,
				startY: start.y,
				currentX: start.x,
				currentY: start.y,
				baseSelection: additive ? effectiveSelection() : [],
				additive,
				moved: false
			};

			$.set(marquee, rectBetween(start, start), true);
		} else {
			selected(null);
			selectedIds([]);

			drag = {
				kind: "pan",
				startX: event.clientX,
				startY: event.clientY,
				originX: viewport().x,
				originY: viewport().y,
				moved: false
			};
		}

		trackPointer(onDragMove, onDragEnd);
	}

	/** 把节点位置恢复到拖动起点（pointercancel 用）。 */
	function restorePositions(origins) {
		return nodes().map((entry) => {
			if (typeof entry !== "object" || entry === null) return entry;

			const record = entry;
			const origin = typeof record.id === "string" ? origins.get(record.id) : undefined;

			return origin === undefined ? entry : { ...record, x: origin.x, y: origin.y };
		});
	}

	function onDragMove(event) {
		const current = drag;

		if (current === null) return;

		const dx = event.clientX - current.startX;
		const dy = event.clientY - current.startY;

		if (Math.abs(dx) + Math.abs(dy) > 3) current.moved = true;

		if (current.kind === "pan") {
			viewport({
				...viewport(),
				x: current.originX + dx,
				y: current.originY + dy
			});

			return;
		}

		if (current.kind === "marquee") {
			const point = worldPoint(event);

			current.currentX = point.x;
			current.currentY = point.y;
			$.set(marquee, rectBetween({ x: current.startX, y: current.startY }, point), true);

			return;
		}

		const zoom = viewport().zoom === 0 ? 1 : viewport().zoom;
		let nextX = dx / zoom;
		let nextY = dy / zoom;

		if (snap()) {
			const movingIds = new Set(current.origins.keys());
			const snapped = snapDelta($.get(diagramNodes), movingIds, { x: nextX, y: nextY });

			nextX = snapped.dx;
			nextY = snapped.dy;
			$.set(guides, snapped.guides, true);
		}

		nodes(nodes().map((entry) => {
			if (typeof entry !== "object" || entry === null) return entry;

			const record = entry;

			if (typeof record.id !== "string") return entry;

			const origin = current.origins.get(record.id);

			if (origin === undefined) return entry;

			return {
				...record,
				x: Math.round(origin.x + nextX),
				y: Math.round(origin.y + nextY)
			};
		}));
	}

	function onDragEnd(event) {
		untrackPointer(onDragMove, onDragEnd);

		const current = drag;

		drag = null;
		$.set(guides, [], true);

		if (current === null) return;

		// pointercancel：指针被系统接管（触控滚动/浏览器手势），回到起点且不提交 action。
		if (event.type === "pointercancel") {
			if (current.kind === "node") nodes(restorePositions(current.origins));
			if (current.kind === "marquee") $.set(marquee, null);
			if (current.kind === "pan") viewport({ ...viewport(), x: current.originX, y: current.originY });

			return;
		}

		if (current.kind === "node") {
			if (current.moved) {
				$$props.actions?.nodeMove?.();
			} else {
				if (current.collapseOnClick) selectOnly(current.nodeId);

				$$props.actions?.nodeClick?.();
			}

			return;
		}

		if (current.kind === "marquee") {
			$.set(marquee, null);

			if (!current.moved) {
				selected(null);
				selectedIds([]);
				$$props.actions?.canvasClick?.();

				return;
			}

			const box = rectBetween({ x: current.startX, y: current.startY }, { x: current.currentX, y: current.currentY });
			const hits = $.get(diagramNodes).filter((node) => nodeInRect(node, box)).map((node) => node.id);

			const ids = current.additive
				? [...new Set([...current.baseSelection, ...hits])]
				: hits;

			selectedIds(ids);
			selected(hits[0] ?? (current.additive ? selected() : null));

			return;
		}

		if (current.moved) {
			$$props.actions?.viewportChange?.();

			return;
		}

		// 空白单击：先做边的几何命中；点中边就选中边，否则保持原有的 canvasClick。
		const zoom = viewport().zoom === 0 ? 1 : viewport().zoom;

		const hitEdge = edgeAtPoint($.get(diagramNodes), $.get(diagramEdges), worldPoint(event), 12 / zoom);

		if (hitEdge !== null) {
			selectEdge(hitEdge);

			return;
		}

		$$props.actions?.canvasClick?.();
	}

	const ARROW_DIRECTIONS = {
		ArrowLeft: { x: -1, y: 0 },
		ArrowRight: { x: 1, y: 0 },
		ArrowUp: { x: 0, y: -1 },
		ArrowDown: { x: 0, y: 1 }
	};

	/** 方向键微调：1px，Shift = 10px；有选中节点才消费事件。 */
	function nudgeSelection(event) {
		const direction = ARROW_DIRECTIONS[event.key];

		if (direction === undefined) return;

		const ids = effectiveSelection();

		if (ids.length === 0) return;

		event.preventDefault();

		const step = event.shiftKey ? 10 : 1;

		nodes(nudgeNodes(nodes(), new Set(ids), direction.x * step, direction.y * step));
		$$props.actions?.nodeMove?.();
	}

	function handleKeyDown(event) {
		if (event.key === "Delete" || event.key === "Backspace") {
			if ($.get(activeEdge) !== null) {
				event.preventDefault();
				deleteActiveEdge();

				return;
			}

			if (selectedIds().length === 0) return;

			event.preventDefault();
			$$props.actions?.deleteSelected?.();

			return;
		}

		nudgeSelection(event);
	}

	function handleDoubleClick(event) {
		if (event.target !== $.get(frame) || $.get(frame) === undefined) return;

		const rect = $.get(frame).getBoundingClientRect();
		const width = rect.width > 0 ? rect.width : $.get(frame).clientWidth;
		const height = rect.height > 0 ? rect.height : $.get(frame).clientHeight;

		if (width <= 0 || height <= 0) return;

		viewport(fitViewport($.get(diagramNodes), { width, height }, 40, minZoom(), maxZoom()));
		$$props.actions?.viewportChange?.();
	}

	var fragment = $.comment();
	var node_1 = $.first_child(fragment);

	{
		var consequent_16 = ($$anchor) => {
			var div = root_17();

			$.attribute_effect(
				div,
				($0, $1) => ({
					...rest,
					class: 'wx-canvas wx-diagram',
					role: 'application',
					'aria-label': '工作流画布',
					tabindex: '0',
					'data-diagram-nodes': $.get(diagramNodes).length,
					'data-diagram-zoom': viewport().zoom,
					'data-selected-count': $0,
					'data-selected-edge': $.get(activeEdge) === null
						? ""
						: `${$.get(activeEdge).from}->${$.get(activeEdge).to}`,
					style: $.get(inlineStyle),
					onwheel: handleWheel,
					onpointerdown: startPan,
					onkeydown: handleKeyDown,
					ondblclick: handleDoubleClick,
					...$1,
					[$.CLASS]: { 'has-grid': grid() }
				}),
				[
					() => effectiveSelection().length,
					() => accessibilityAttributes($$props.a11y)
				],
				void 0,
				void 0,
				'svelte-1spi8p0'
			);

			var div_1 = $.child(div);
			let styles;
			var svg = $.child(div_1);
			var node_2 = $.child(svg);

			$.each(node_2, 19, () => $.get(diagramEdges), (edge, index) => edge.from + "->" + edge.to + ":" + index, ($$anchor, edge) => {
				const path = $.derived(() => edgePath($.get(nodeById).get($.get(edge).from), $.get(nodeById).get($.get(edge).to)));
				var fragment_1 = $.comment();
				var node_3 = $.first_child(fragment_1);

				{
					var consequent_2 = ($$anchor) => {
						const edgeSelected = $.derived(() => isEdgeSelected($.get(edge)));
						var fragment_2 = root_1();
						var path_1 = $.first_child(fragment_2);
						let classes;
						var node_4 = $.sibling(path_1);

						{
							var consequent_1 = ($$anchor) => {
								const labelPoint = $.derived(() => edgeLabelPoint($.get(nodeById).get($.get(edge).from), $.get(nodeById).get($.get(edge).to)));
								var fragment_3 = $.comment();
								var node_5 = $.first_child(fragment_3);

								{
									var consequent = ($$anchor) => {
										var text = root();
										var text_1 = $.only_child(text, true);

										$.template_effect(() => {
											$.set_attribute(text, 'x', $.get(labelPoint).x);
											$.set_attribute(text, 'y', $.get(labelPoint).y);
											$.set_attribute(text, 'data-edge-label', `${$.get(edge).from}->${$.get(edge).to}`);
											$.set_text(text_1, $.get(edge).label);
										});

										$.append($$anchor, text);
									};

									$.if(node_5, ($$render) => {
										if ($.get(labelPoint) !== null) $$render(consequent);
									});
								}

								$.append($$anchor, fragment_3);
							};

							$.if(node_4, ($$render) => {
								if ($.get(edge).label !== undefined && $.get(edge).label !== "") $$render(consequent_1);
							});
						}

						$.template_effect(() => {
							classes = $.set_class(path_1, 0, 'wx-diagram-edge svelte-1spi8p0', null, classes, {
								'is-selected': $.get(edgeSelected),
								'is-dashed': $.get(edge).dashed === true
							});

							$.set_attribute(path_1, 'd', $.get(path));
							$.set_attribute(path_1, 'data-edge', `${$.get(edge).from}->${$.get(edge).to}`);
							$.set_attribute(path_1, 'data-edge-tone', $.get(edge).tone ?? "default");
							$.set_attribute(path_1, 'data-edge-dashed', $.get(edge).dashed === true ? "true" : "false");
							$.set_attribute(path_1, 'data-edge-selected', $.get(edgeSelected) ? "true" : "false");
						});

						$.append($$anchor, fragment_2);
					};

					$.if(node_3, ($$render) => {
						if ($.get(path) !== null) $$render(consequent_2);
					});
				}

				$.append($$anchor, fragment_1);
			});

			var node_6 = $.sibling(node_2);

			{
				var consequent_4 = ($$anchor) => {
					const fromNode = $.derived(() => $.get(nodeById).get($.get(connect).from));
					var fragment_4 = $.comment();
					var node_7 = $.first_child(fragment_4);

					{
						var consequent_3 = ($$anchor) => {
							const origin = $.derived(() => $.get(connect).side === "bottom"
								? {
									x: $.get(fromNode).x + $.get(fromNode).width / 2,
									y: $.get(fromNode).y + $.get(fromNode).height
								}
								: {
									x: $.get(fromNode).x + $.get(fromNode).width,
									y: $.get(fromNode).y + $.get(fromNode).height / 2
								});

							var path_2 = root_2();

							$.template_effect(() => $.set_attribute(path_2, 'd', `M ${$.get(origin).x} ${$.get(origin).y} L ${$.get(connect).x} ${$.get(connect).y}`));
							$.append($$anchor, path_2);
						};

						$.if(node_7, ($$render) => {
							if ($.get(fromNode) !== undefined) $$render(consequent_3);
						});
					}

					$.append($$anchor, fragment_4);
				};

				$.if(node_6, ($$render) => {
					if ($.get(connect) !== null) $$render(consequent_4);
				});
			}

			var node_8 = $.sibling(node_6);

			{
				var consequent_6 = ($$anchor) => {
					const endpoints = $.derived(() => edgeEndpoints($.get(nodeById).get($.get(reconnect).edge.from), $.get(nodeById).get($.get(reconnect).edge.to)));
					var fragment_5 = $.comment();
					var node_9 = $.first_child(fragment_5);

					{
						var consequent_5 = ($$anchor) => {
							var path_3 = root_3();

							$.template_effect(() => $.set_attribute(path_3, 'd', $.get(reconnect).end === "to"
								? `M ${$.get(endpoints).from.x} ${$.get(endpoints).from.y} L ${$.get(reconnect).x} ${$.get(reconnect).y}`
								: `M ${$.get(reconnect).x} ${$.get(reconnect).y} L ${$.get(endpoints).to.x} ${$.get(endpoints).to.y}`));

							$.append($$anchor, path_3);
						};

						$.if(node_9, ($$render) => {
							if ($.get(endpoints) !== null) $$render(consequent_5);
						});
					}

					$.append($$anchor, fragment_5);
				};

				$.if(node_8, ($$render) => {
					if ($.get(reconnect) !== null) $$render(consequent_6);
				});
			}

			var node_10 = $.sibling(node_8);

			$.each(node_10, 19, () => $.get(guides), (guide, index) => guide.axis + ":" + index, ($$anchor, guide) => {
				var line = root_4();

				$.template_effect(() => {
					$.set_attribute(line, 'data-align-guide', $.get(guide).axis);
					$.set_attribute(line, 'x1', $.get(guide).axis === "x" ? $.get(guide).position : $.get(guide).start);
					$.set_attribute(line, 'y1', $.get(guide).axis === "x" ? $.get(guide).start : $.get(guide).position);
					$.set_attribute(line, 'x2', $.get(guide).axis === "x" ? $.get(guide).position : $.get(guide).end);
					$.set_attribute(line, 'y2', $.get(guide).axis === "x" ? $.get(guide).end : $.get(guide).position);
				});

				$.append($$anchor, line);
			});

			$.reset(svg);

			var node_11 = $.sibling(svg, 2);

			$.each(node_11, 17, () => $.get(diagramNodes), (node) => node.id, ($$anchor, node) => {
				const nodeSelected = $.derived(() => isNodeSelected($.get(node).id));
				var button = root_10();
				let classes_1;
				let styles_1;
				var node_12 = $.sibling($.child(button), 2);

				{
					var consequent_7 = ($$anchor) => {
						var svg_1 = root_6();

						$.each(svg_1, 20, () => ($.get(node).status === "success" ? ICON_PATHS.check : ICON_PATHS.warning) ?? FALLBACK_ICON_PATHS, (path) => path, ($$anchor, path) => {
							var path_4 = root_5();

							$.template_effect(() => $.set_attribute(path_4, 'd', path));
							$.append($$anchor, path_4);
						});

						$.reset(svg_1);
						$.template_effect(() => $.set_attribute(svg_1, 'data-status-icon', $.get(node).status));
						$.append($$anchor, svg_1);
					};

					$.if(node_12, ($$render) => {
						if ($.get(node).status === "success" || $.get(node).status === "error") $$render(consequent_7);
					});
				}

				var node_13 = $.sibling(node_12, 2);

				{
					var consequent_8 = ($$anchor) => {
						var svg_2 = root_7();

						$.each(svg_2, 20, () => ICON_PATHS[$.get(node).icon] ?? FALLBACK_ICON_PATHS, (path) => path, ($$anchor, path) => {
							var path_5 = root_5();

							$.template_effect(() => $.set_attribute(path_5, 'd', path));
							$.append($$anchor, path_5);
						});

						$.reset(svg_2);
						$.append($$anchor, svg_2);
					};

					$.if(node_13, ($$render) => {
						if ($.get(node).icon !== "") $$render(consequent_8);
					});
				}

				var span = $.sibling(node_13, 2);
				var node_14 = $.child(span);

				{
					var consequent_9 = ($$anchor) => {
						var span_1 = root_8();
						var text_2 = $.only_child(span_1, true);

						$.template_effect(() => $.set_text(text_2, $.get(node).overline));
						$.append($$anchor, span_1);
					};

					$.if(node_14, ($$render) => {
						if ($.get(node).overline !== "") $$render(consequent_9);
					});
				}

				var span_2 = $.sibling(node_14, 2);
				var text_3 = $.only_child(span_2, true);
				var node_15 = $.sibling(span_2, 2);

				{
					var consequent_10 = ($$anchor) => {
						var span_3 = root_9();
						var text_4 = $.only_child(span_3, true);

						$.template_effect(() => $.set_text(text_4, $.get(node).subtitle));
						$.append($$anchor, span_3);
					};

					$.if(node_15, ($$render) => {
						if ($.get(node).subtitle !== "") $$render(consequent_10);
					});
				}

				$.reset(span);

				var span_4 = $.sibling(span, 2);
				var span_5 = $.sibling(span_4, 2);
				var span_6 = $.sibling(span_5, 2);
				var span_7 = $.sibling(span_6, 2);

				$.reset(button);

				$.template_effect(() => {
					classes_1 = $.set_class(button, 1, 'wx-diagram-node svelte-1spi8p0', null, classes_1, {
						'is-selected': $.get(nodeSelected),
						'status-success': $.get(node).status === "success",
						'status-error': $.get(node).status === "error",
						'status-running': $.get(node).status === "running",
						'status-pending': $.get(node).status === "pending"
					});

					$.set_attribute(button, 'data-node-id', $.get(node).id);
					$.set_attribute(button, 'data-node-kind', $.get(node).kind);
					$.set_attribute(button, 'data-node-status', $.get(node).status);
					$.set_attribute(button, 'data-node-selected', $.get(nodeSelected) ? "true" : "false");
					$.set_attribute(button, 'data-node-primary', selected() === $.get(node).id ? "true" : "false");

					styles_1 = $.set_style(button, '', styles_1, {
						left: `${$.get(node).x}px`,
						top: `${$.get(node).y}px`,
						width: `${$.get(node).width}px`,
						height: `${$.get(node).height}px`
					});

					$.set_text(text_3, $.get(node).label);
					$.set_attribute(span_4, 'data-port-node', $.get(node).id);
					$.set_attribute(span_5, 'data-port-node', $.get(node).id);
					$.set_attribute(span_6, 'data-port-node', $.get(node).id);
					$.set_attribute(span_7, 'data-port-node', $.get(node).id);
				});

				$.delegated('pointerdown', button, (event) => startNodeDrag(event, $.get(node).id));

				$.delegated('click', button, (event) => {
					// 键盘 Enter/Space 产生 detail=0 的 click；鼠标选择已在 pointerup 处理。
					if (event.detail === 0) selectOnly($.get(node).id);
				});

				$.delegated('dblclick', button, () => $$props.actions?.nodeDoubleClick?.({ nodeId: $.get(node).id }));
				$.delegated('pointerdown', span_6, (event) => startConnect(event, $.get(node).id, "right"));
				$.delegated('pointerdown', span_7, (event) => startConnect(event, $.get(node).id, "bottom"));
				$.append($$anchor, button);
			});

			var node_16 = $.sibling(node_11, 2);

			{
				var consequent_11 = ($$anchor) => {
					const toolbar = $.derived(() => $.get(toolbarNode));
					var div_2 = root_12();
					let styles_2;

					$.each(div_2, 20, () => $.get(toolbar).tools, (tool) => tool, ($$anchor, tool) => {
						var button_1 = root_11();
						var svg_3 = $.child(button_1);

						$.each(svg_3, 20, () => ICON_PATHS[tool] ?? FALLBACK_ICON_PATHS, (path) => path, ($$anchor, path) => {
							var path_6 = root_5();

							$.template_effect(() => $.set_attribute(path_6, 'd', path));
							$.append($$anchor, path_6);
						});

						$.reset(svg_3);
						$.reset(button_1);

						$.template_effect(() => {
							$.set_attribute(button_1, 'data-node-tool', tool);
							$.set_attribute(button_1, 'data-node-tool-node', $.get(toolbar).id);
							$.set_attribute(button_1, 'title', tool);
							$.set_attribute(button_1, 'aria-label', `${tool} ${$.get(toolbar).label}`);
						});

						$.delegated('pointerdown', button_1, (event) => event.stopPropagation());

						$.delegated('click', button_1, (event) => {
							event.stopPropagation();
							$$props.actions?.nodeTool?.({ nodeId: $.get(toolbar).id, tool });
						});

						$.append($$anchor, button_1);
					});

					$.reset(div_2);

					$.template_effect(() => {
						$.set_attribute(div_2, 'data-node-tools', $.get(toolbar).id);

						styles_2 = $.set_style(div_2, '', styles_2, {
							left: `${$.get(toolbar).x + $.get(toolbar).width - $.get(toolbar).tools.length * 32}px`,
							top: `${$.get(toolbar).y - 36}px`
						});
					});

					$.append($$anchor, div_2);
				};

				$.if(node_16, ($$render) => {
					if ($.get(toolbarNode) !== null && $.get(toolbarNode).tools.length > 0) $$render(consequent_11);
				});
			}

			var node_17 = $.sibling(node_16, 2);

			{
				var consequent_13 = ($$anchor) => {
					const edge = $.derived(() => $.get(activeEdge));
					const endpoints = $.derived(() => edgeEndpoints($.get(nodeById).get($.get(edge).from), $.get(nodeById).get($.get(edge).to)));
					var fragment_6 = $.comment();
					var node_18 = $.first_child(fragment_6);

					{
						var consequent_12 = ($$anchor) => {
							var fragment_7 = root_13();
							var button_2 = $.first_child(fragment_7);
							let styles_3;
							var button_3 = $.sibling(button_2, 2);
							let styles_4;

							$.template_effect(() => {
								styles_3 = $.set_style(button_2, '', styles_3, {
									left: `${$.get(endpoints).from.x}px`,
									top: `${$.get(endpoints).from.y}px`
								});

								styles_4 = $.set_style(button_3, '', styles_4, {
									left: `${$.get(endpoints).to.x}px`,
									top: `${$.get(endpoints).to.y}px`
								});
							});

							$.delegated('pointerdown', button_2, (event) => startReconnect(event, $.get(edge), "from"));
							$.delegated('pointerdown', button_3, (event) => startReconnect(event, $.get(edge), "to"));
							$.append($$anchor, fragment_7);
						};

						$.if(node_18, ($$render) => {
							if ($.get(endpoints) !== null) $$render(consequent_12);
						});
					}

					$.append($$anchor, fragment_6);
				};

				$.if(node_17, ($$render) => {
					if ($.get(activeEdge) !== null) $$render(consequent_13);
				});
			}

			var node_19 = $.sibling(node_17, 2);

			{
				var consequent_14 = ($$anchor) => {
					var div_3 = root_14();
					let styles_5;

					$.template_effect(() => styles_5 = $.set_style(div_3, '', styles_5, {
						left: `${$.get(marquee).x}px`,
						top: `${$.get(marquee).y}px`,
						width: `${$.get(marquee).width}px`,
						height: `${$.get(marquee).height}px`
					}));

					$.append($$anchor, div_3);
				};

				$.if(node_19, ($$render) => {
					if ($.get(marquee) !== null) $$render(consequent_14);
				});
			}

			$.reset(div_1);

			var node_20 = $.sibling(div_1, 2);

			{
				var consequent_15 = ($$anchor) => {
					const layout = $.derived(() => minimapLayout($.get(diagramNodes), viewport(), $.get(frameSize)));
					var svg_4 = root_16();
					var node_21 = $.child(svg_4);

					$.each(node_21, 17, () => $.get(layout).nodes, (node) => node.id, ($$anchor, node) => {
						var rect_1 = root_15();

						$.template_effect(() => {
							$.set_attribute(rect_1, 'data-minimap-node', $.get(node).id);
							$.set_attribute(rect_1, 'x', $.get(node).x);
							$.set_attribute(rect_1, 'y', $.get(node).y);
							$.set_attribute(rect_1, 'width', $.get(node).width);
							$.set_attribute(rect_1, 'height', $.get(node).height);
						});

						$.append($$anchor, rect_1);
					});

					var rect_2 = $.sibling(node_21);

					$.reset(svg_4);

					$.template_effect(() => {
						$.set_attribute(svg_4, 'width', $.get(layout).width);
						$.set_attribute(svg_4, 'height', $.get(layout).height);
						$.set_attribute(rect_2, 'x', $.get(layout).viewport.x);
						$.set_attribute(rect_2, 'y', $.get(layout).viewport.y);
						$.set_attribute(rect_2, 'width', $.get(layout).viewport.width);
						$.set_attribute(rect_2, 'height', $.get(layout).viewport.height);
					});

					$.delegated('pointerdown', svg_4, handleMinimap);
					$.append($$anchor, svg_4);
				};

				$.if(node_20, ($$render) => {
					if (minimap()) $$render(consequent_15);
				});
			}

			$.reset(div);
			$.bind_this(div, ($$value) => $.set(frame, $$value), () => $.get(frame));

			$.template_effect(() => styles = $.set_style(div_1, '', styles, {
				transform: `translate(${viewport().x}px, ${viewport().y}px) scale(${viewport().zoom})`
			}));

			$.append($$anchor, div);
		};

		var alternate = ($$anchor) => {
			var canvas_1 = root_18();

			$.attribute_effect(
				canvas_1,
				($0) => ({
					...rest,
					class: 'wx-canvas',
					'data-scene-shapes': $.get(shapes).length,
					style: $.get(inlineStyle),
					...$0
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-1spi8p0'
			);

			$.bind_this(canvas_1, ($$value) => $.set(canvasElement, $$value), () => $.get(canvasElement));
			$.append($$anchor, canvas_1);
		};

		$.if(node_1, ($$render) => {
			if ($.get(isDiagram)) $$render(consequent_16); else $$render(alternate, -1);
		});
	}

	$.append($$anchor, fragment);
	$.pop();
}

$.delegate(['pointerdown', 'click', 'dblclick']);
