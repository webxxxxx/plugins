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
	'variant',
	'lines',
	'width',
	'height',
	'animation',
	'label',
	'style',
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

var root = $.from_html(`<span class="wx-skeleton-line svelte-9pyl37"></span>`);
var root_1 = $.from_html(`<span class="wx-skeleton-block svelte-9pyl37"></span>`);
var root_2 = $.from_html(`<div><span class="wx-skeleton-sr svelte-9pyl37"> </span> <!></div>`);

export default function Skeleton($$anchor, $$props) {
	$.push($$props, true);

	let variant = $.prop($$props, 'variant', 3, "text"),
		lines = $.prop($$props, 'lines', 3, 3),
		animation = $.prop($$props, 'animation', 3, "pulse"),
		label = $.prop($$props, 'label', 3, "加载中"),
		rest = $.rest_props($$props, rest_excludes);

	/** text 变体的行数。 */
	const lineCount = $.derived(() => variant() === "text" ? Math.max(1, Math.min(20, Math.trunc(lines()))) : 0);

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
		}),
		$$props.height !== undefined ? `--skeleton-height:${$$props.height}px` : "",
		$$props.width !== undefined ? `--skeleton-width:${$$props.width}px` : ""
	));

	var div = root_2();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-skeleton',
			role: 'status',
			'aria-busy': 'true',
			'data-variant': variant(),
			'data-animation': animation(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-9pyl37'
	);

	var span = $.child(div);
	var text = $.only_child(span, true);
	var node = $.sibling(span, 2);

	{
		var consequent = ($$anchor) => {
			var fragment = $.comment();
			var node_1 = $.first_child(fragment);

			$.each(node_1, 16, () => Array.from({ length: $.get(lineCount) }, (_, index) => index), (line) => line, ($$anchor, line) => {
				var span_1 = root();

				$.append($$anchor, span_1);
			});

			$.append($$anchor, fragment);
		};

		var alternate = ($$anchor) => {
			var span_2 = root_1();

			$.append($$anchor, span_2);
		};

		$.if(node, ($$render) => {
			if (variant() === "text") $$render(consequent); else $$render(alternate, -1);
		});
	}

	$.reset(div);
	$.template_effect(() => $.set_text(text, label()));
	$.append($$anchor, div);
	$.pop();
}
