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
	'value',
	'max',
	'disabled',
	'readonly',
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

var root = $.from_html(`<button type="button" role="radio">★</button>`);
var root_1 = $.from_html(`<div><!> <span class="wx-rating-value svelte-3eiy3t"> </span></div>`);

export default function Rating($$anchor, $$props) {
	const id = $.props_id();

	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, 0),
		max = $.prop($$props, 'max', 3, 5),
		disabled = $.prop($$props, 'disabled', 3, false),
		readonly = $.prop($$props, 'readonly', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	const count = $.derived(() => Number.isFinite(max()) && max() > 0 ? Math.min(10, Math.trunc(max())) : 5);

	const current = $.derived(() => Number.isFinite(value())
		? Math.min($.get(count), Math.max(0, Math.round(value())))
		: 0);

	function select(next) {
		if (disabled() || readonly() || next === $.get(current)) return;

		value(next);
		$$props.actions?.change?.({ value: next });
	}

	function onKeydown(event, index) {
		if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;

		event.preventDefault();

		const delta = event.key === "ArrowRight" ? 1 : -1;
		const next = Math.min($.get(count), Math.max(1, index + delta));

		select(next);
		document.getElementById(`wx-rating-${id}-${next}`)?.focus();
	}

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

	var div = root_1();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-rating',
			role: 'radiogroup',
			'aria-label': '评分',
			style: $.get(inlineStyle),
			...$0,
			[$.CLASS]: { 'is-disabled': disabled() || readonly() }
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-3eiy3t'
	);

	var node = $.child(div);

	$.each(node, 16, () => Array.from({ length: $.get(count) }, (_, index) => index + 1), (star) => star, ($$anchor, star) => {
		var button = root();
		let classes;

		$.template_effect(() => {
			$.set_attribute(button, 'id', `wx-rating-${id}-${star}`);
			classes = $.set_class(button, 1, 'wx-rating-star svelte-3eiy3t', null, classes, { 'is-on': star <= $.get(current) });
			$.set_attribute(button, 'aria-checked', star === $.get(current));
			$.set_attribute(button, 'aria-label', `${star} 星`);
			button.disabled = disabled() || readonly();
			$.set_attribute(button, 'tabindex', star === $.get(current) || $.get(current) === 0 && star === 1 ? 0 : -1);
			$.set_attribute(button, 'data-rating-value', star);
		});

		$.delegated('click', button, () => select(star));
		$.delegated('keydown', button, (event) => onKeydown(event, star));
		$.append($$anchor, button);
	});

	var span = $.sibling(node, 2);
	var text = $.only_child(span);

	$.reset(div);
	$.template_effect(() => $.set_text(text, `${$.get(current) ?? ''} / ${$.get(count) ?? ''}`));
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
