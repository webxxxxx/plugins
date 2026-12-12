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
	'size',
	'label',
	'tone',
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

var root = $.from_html(`<span><span class="wx-spinner-ring svelte-xdz607" aria-hidden="true"></span> <span class="wx-spinner-label"> </span></span>`);

export default function Spinner($$anchor, $$props) {
	$.push($$props, true);

	let size = $.prop($$props, 'size', 3, "md"),
		label = $.prop($$props, 'label', 3, "加载中"),
		tone = $.prop($$props, 'tone', 3, "default"),
		rest = $.rest_props($$props, rest_excludes);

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

	var span = root();

	$.attribute_effect(
		span,
		($0) => ({
			...rest,
			class: 'wx-spinner',
			role: 'status',
			'data-size': size(),
			'data-tone': tone(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-xdz607'
	);

	var span_1 = $.sibling($.child(span), 2);
	var text = $.only_child(span_1, true);

	$.reset(span);
	$.template_effect(() => $.set_text(text, label()));
	$.append($$anchor, span);
	$.pop();
}
