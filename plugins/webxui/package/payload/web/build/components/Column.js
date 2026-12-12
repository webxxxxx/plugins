import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { layoutStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'gap',
	'align',
	'justify',
	'weight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'gapX',
	'gapY',
	'padding',
	'paddingX',
	'paddingY',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'overflow',
	'style',
	'a11y',
	'children'
]);

var root = $.from_html(`<div><!></div>`);

export default function Column($$anchor, $$props) {
	$.push($$props, true);

	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	let rest = $.rest_props($$props, rest_excludes);

	// 布局契约（尺寸/间距/flex）与样式契约（外观）各产出一段，这里只负责拼。
	const inlineStyle = $.derived(() => joinDeclarations(
		layoutStyleOf({
			gap: $$props.gap,
			align: $$props.align,
			justify: $$props.justify,
			weight: $$props.weight,
			grow: $$props.grow,
			shrink: $$props.shrink,
			basis: $$props.basis,
			alignSelf: $$props.alignSelf,
			order: $$props.order,
			widthPercent: $$props.widthPercent,
			heightPercent: $$props.heightPercent,
			gapX: $$props.gapX,
			gapY: $$props.gapY,
			padding: $$props.padding,
			paddingX: $$props.paddingX,
			paddingY: $$props.paddingY,
			width: $$props.width,
			height: $$props.height,
			minWidth: $$props.minWidth,
			minHeight: $$props.minHeight,
			maxWidth: $$props.maxWidth,
			maxHeight: $$props.maxHeight,
			overflow: $$props.overflow
		}),
		styleDeclarationsOf($$props.style)
	));

	var div = root();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-column',
			...$0,
			style: $.get(inlineStyle)
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1ywvv16'
	);

	var node = $.child(div);

	$.snippet(node, () => $$props.children ?? $.noop);
	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}
