import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, layoutStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'columns',
	'gap',
	'gapX',
	'gapY',
	'padding',
	'paddingX',
	'paddingY',
	'align',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'style',
	'a11y',
	'children'
]);

var root = $.from_html(`<div><!></div>`);

export default function Grid($$anchor, $$props) {
	$.push($$props, true);

	let columns = $.prop($$props, 'columns', 3, 2),
		gap = $.prop($$props, 'gap', 3, 12),
		rest = $.rest_props($$props, rest_excludes);

	/** 列数（1–12）：等宽网格。 */
	/** 间距（DIP）；gapX / gapY 按轴覆盖。 */
	/** 单元格在行内的垂直对齐。 */
	const columnCount = $.derived(() => Number.isFinite(columns()) ? Math.min(12, Math.max(1, Math.trunc(columns()))) : 1);

	const inlineStyle = $.derived(() => joinDeclarations(
		"display:grid",
		`grid-template-columns:repeat(${$.get(columnCount)}, minmax(0, 1fr))`,
		layoutStyleOf({
			gap: gap(),
			gapX: $$props.gapX,
			gapY: $$props.gapY,
			padding: $$props.padding,
			paddingX: $$props.paddingX,
			paddingY: $$props.paddingY,
			align: $$props.align,
			width: $$props.width,
			height: $$props.height,
			minWidth: $$props.minWidth,
			minHeight: $$props.minHeight,
			maxWidth: $$props.maxWidth,
			maxHeight: $$props.maxHeight
		}),
		styleDeclarationsOf($$props.style),
		boxStyleOf({
			width: $$props.width,
			height: $$props.height,
			minWidth: $$props.minWidth,
			minHeight: $$props.minHeight,
			maxWidth: $$props.maxWidth,
			maxHeight: $$props.maxHeight
		})
	));

	var div = root();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-grid',
			'data-columns': $.get(columnCount),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-70ys9k'
	);

	var node = $.child(div);

	$.snippet(node, () => $$props.children ?? $.noop);
	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}
