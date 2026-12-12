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
	'text',
	'tone',
	'dot',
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

var root = $.from_html(`<span class="wx-badge-dot svelte-4pwcnp" aria-hidden="true"></span>`);
var root_1 = $.from_html(`<span class="wx-badge-text"> </span>`);
var root_2 = $.from_html(`<span><!> <!></span>`);

export default function Badge($$anchor, $$props) {
	$.push($$props, true);

	let text = $.prop($$props, 'text', 3, ""),
		tone = $.prop($$props, 'tone', 3, "neutral"),
		dot = $.prop($$props, 'dot', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 徽标文字或计数。 */
	/** 显示状态圆点；没有文字时只显示点。 */
	const interactive = $.derived(() => $$props.actions?.action !== undefined);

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

	var span = root_2();

	$.attribute_effect(
		span,
		($0) => ({
			...rest,
			class: 'wx-badge',
			'data-tone': tone(),
			'data-text': text() !== "",
			role: $.get(interactive) ? "button" : text() === "" && dot() ? "img" : undefined,
			tabindex: $.get(interactive) ? 0 : undefined,
			onclick: $.get(interactive) ? () => $$props.actions?.action?.() : undefined,
			onkeydown: $.get(interactive)
				? (event) => {
					if (event.key === "Enter" || event.key === " ") {
						event.preventDefault();
						$$props.actions?.action?.();
					}
				}
				: undefined,
			style: $.get(inlineStyle),
			'aria-label': text() === "" && dot() ? "状态" : undefined,
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-4pwcnp'
	);

	var node = $.child(span);

	{
		var consequent = ($$anchor) => {
			var span_1 = root();

			$.append($$anchor, span_1);
		};

		$.if(node, ($$render) => {
			if (dot()) $$render(consequent);
		});
	}

	var node_1 = $.sibling(node, 2);

	{
		var consequent_1 = ($$anchor) => {
			var span_2 = root_1();
			var text_1 = $.only_child(span_2, true);

			$.template_effect(() => $.set_text(text_1, text()));
			$.append($$anchor, span_2);
		};

		$.if(node_1, ($$render) => {
			if (text() !== "") $$render(consequent_1);
		});
	}

	$.reset(span);
	$.append($$anchor, span);
	$.pop();
}
