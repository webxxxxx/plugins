import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'items',
	'itemHeight',
	'height',
	'overscan',
	'children',
	'style',
	'width',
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

export default function VirtualList($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		itemHeight = $.prop($$props, 'itemHeight', 3, 40),
		height = $.prop($$props, 'height', 3, 320),
		overscan = $.prop($$props, 'overscan', 3, 4),
		rest = $.rest_props($$props, rest_excludes);

	/** 数据项；AOT/静态实现用它做计数与占位，runtime 适配器用 children 节点数分片。 */
	/** 固定行高（DIP）；虚拟化按这个高度估算窗口。 */
	/** 视口高度（DIP）。 */
	/** 视口上下各多渲染几行，滚动时不闪白。 */
	const count = $.derived(() => Array.isArray(items()) ? items().length : 0);

	const rowHeight = $.derived(() => Number.isFinite(itemHeight()) && itemHeight() > 0 ? Math.trunc(itemHeight()) : 40);
	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));
	var div = root();

	$.attribute_effect(
		div,
		($0, $1) => ({
			...rest,
			...$0,
			class: 'wx-virtual-list',
			role: 'list',
			'data-count': $.get(count),
			'data-item-height': $.get(rowHeight),
			style: $1
		}),
		[
			() => accessibilityAttributes($$props.a11y),
			() => joinDeclarations(
				$.get(inlineStyle),
				`height:${Number.isFinite(height()) && height() > 0 ? Math.trunc(height()) : 320}px`,
				boxStyleOf({
					width: $$props.width,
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
		'svelte-1rpx0wd'
	);

	var node = $.child(div);

	$.snippet(node, () => $$props.children ?? $.noop);
	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}
