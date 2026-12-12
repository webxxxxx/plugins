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
	'weight',
	'children',
	'padding',
	'variant',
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

var root = $.from_html(`<section><!></section>`);

export default function Card($$anchor, $$props) {
	$.push($$props, true);

	let variant = $.prop($$props, 'variant', 3, "elevated"),
		rest = $.rest_props($$props, rest_excludes);

	/** 内边距（DIP）；不给就用默认 token 间距。 */
	/** 形态：plain（无边框无阴影）/ outlined（边框）/ elevated（边框 + 阴影）。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const inlineStyle = $.derived(() => joinDeclarations(styleDeclarationsOf($$props.style), $$props.padding !== undefined && Number.isFinite($$props.padding) && $$props.padding >= 0 ? `padding:${Math.trunc($$props.padding)}px` : "", $$props.weight !== undefined && Number.isFinite($$props.weight) ? `flex-grow:${$$props.weight}` : ""));

	var section = root();
	var event_handler = () => $$props.actions?.click?.();

	$.attribute_effect(
		section,
		($0, $1) => ({
			...rest,
			class: 'wx-card',
			...$0,
			'data-variant': variant(),
			style: $1,
			onclick: event_handler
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
		'svelte-70yxyu'
	);

	var node = $.child(section);

	$.snippet(node, () => $$props.children ?? $.noop);
	$.reset(section);
	$.append($$anchor, section);
	$.pop();
}
