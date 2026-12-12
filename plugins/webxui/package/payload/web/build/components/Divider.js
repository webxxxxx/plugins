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
	'direction',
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

var root = $.from_html(`<div></div>`);

export default function Divider($$anchor, $$props) {
	$.push($$props, true);

	let direction = $.prop($$props, 'direction', 3, "horizontal"),
		rest = $.rest_props($$props, rest_excludes);

	/** 分割方向；horizontal = 横线，vertical = 竖线（需要父容器有高度）。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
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
	));

	var div = root();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-divider',
			'data-direction': direction(),
			role: 'separator',
			'aria-orientation': direction() === "vertical" ? "vertical" : "horizontal",
			style: $.get(inlineStyle),
			...$0,
			[$.CLASS]: { 'is-vertical': direction() === "vertical" }
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-xffpbz'
	);

	$.append($$anchor, div);
	$.pop();
}
