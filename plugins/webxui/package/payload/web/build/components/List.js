import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'direction',
	'children',
	'gap',
	'separator',
	'responsive',
	'actions',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root = $.from_html(`<div><!></div>`);

export default function List($$anchor, $$props) {
	$.push($$props, true);

	let direction = $.prop($$props, 'direction', 3, "vertical"),
		separator = $.prop($$props, 'separator', 3, false),
		responsive = $.prop($$props, 'responsive', 3, "none"),
		rest = $.rest_props($$props, rest_excludes);

	/** 子元素间距（DIP）；不给就用默认 token 间距。 */
	/** 相邻子元素之间画分隔线。 */
	/** 移动端把直接子项变成卡片（单份 DOM，不复制布局）。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	let container = $.state(void 0);

	const inlineStyle = $.derived(() => joinDeclarations(styleDeclarationsOf($$props.style), $$props.gap !== undefined && Number.isFinite($$props.gap) && $$props.gap >= 0 ? `gap:${Math.trunc($$props.gap)}px` : ""));

	/** node 是列表根的直接子元素时返回下标，否则 -1。 */
	function indexOfDirectChild(node) {
		const children = $.get(container)?.children;

		if (children === undefined) return -1;

		for (let index = 0; index < children.length; index += 1) {
			if (children[index] === node) return index;
		}

		return -1;
	}

	// 点击委托：子元素是 slot 渲染出来的，没法逐个挂 onclick，所以从 event.target
	// 往上找最近的「直接子元素」，命中即视为点了该项，并把下标作为事件 payload。
	function handleClick(event) {
		const target = event.target;

		if (!(target instanceof Element)) return;

		for (let node = target; node !== null && node !== $.get(container); node = node.parentElement) {
			const index = indexOfDirectChild(node);

			if (index >= 0) {
				$$props.actions?.itemClick?.({ index });

				return;
			}
		}
	}

	var div = root();

	$.attribute_effect(
		div,
		($0, $1) => ({
			...rest,
			...$0,
			class: 'wx-list',
			'data-direction': direction(),
			'data-separator': separator(),
			'data-responsive': responsive(),
			style: $1,
			onclick: handleClick
		}),
		[
			() => accessibilityAttributes($$props.a11y),
			() => joinDeclarations(
				$.get(inlineStyle),
				boxStyleOf({
					width: $$props.width,
					height: $$props.height,
					minWidth: $$props.minWidth,
					minHeight: $$props.minHeight,
					maxWidth: $$props.maxWidth,
					maxHeight: $$props.maxHeight
				}),
				flexItemStyleOf({
					grow: $$props.grow,
					shrink: $$props.shrink,
					basis: $$props.basis,
					alignSelf: $$props.alignSelf,
					order: $$props.order,
					widthPercent: $$props.widthPercent,
					heightPercent: $$props.heightPercent
				})
			)
		],
		void 0,
		void 0,
		'svelte-70o1bw'
	);

	var node_1 = $.child(div);

	$.snippet(node_1, () => $$props.children ?? $.noop);
	$.reset(div);
	$.bind_this(div, ($$value) => $.set(container, $$value), () => $.get(container));
	$.append($$anchor, div);
	$.pop();
}
