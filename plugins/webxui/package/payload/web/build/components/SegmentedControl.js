import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { normalizeChoices } from "./choices.js";
import { nextEnabledIndex } from "./roving.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'options',
	'label',
	'disabled',
	'size',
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

var root_1 = $.from_html(`<span class="wx-segmented-label svelte-co2v51"> </span>`);
var root_2 = $.from_html(`<button type="button" role="radio"> </button>`);
var root_3 = $.from_html(`<div><!> <div class="wx-segmented-track svelte-co2v51"></div></div>`);

export default function SegmentedControl($$anchor, $$props) {
	const /** 选中值；双向绑定到 dataModel。 */
	/** 选项：`{ label, value, disabled? }[]` 或纯字符串数组。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		options = $.prop($$props, 'options', 19, () => []),
		disabled = $.prop($$props, 'disabled', 3, false),
		size = $.prop($$props, 'size', 3, "md"),
		rest = $.rest_props($$props, rest_excludes);

	const labelId = `wx-segmented-label-${instanceId}`;
	const choices = $.derived(() => normalizeChoices(options()));

	/** 选中项与 roving tabindex 分开：当前值非法时不能假装第一个已选中。 */
	const selectedIndex = $.derived(() => $.get(choices).findIndex((choice) => choice.value === value()));

	const focusIndex = $.derived(() => {
		if ($.get(selectedIndex) >= 0 && $.get(choices)[$.get(selectedIndex)]?.disabled !== true) return $.get(selectedIndex);

		const first = $.get(choices).findIndex((choice) => !choice.disabled);

		return first >= 0 ? first : 0;
	});

	let root = $.state(void 0);

	function select(index) {
		const choice = $.get(choices)[index];

		if (choice === undefined || disabled() || choice.disabled) return;
		if (value() === choice.value) return;

		value(choice.value);
		$$props.actions?.change?.({ value: choice.value });
	}

	function focusSegment(index) {
		$.get(root)?.querySelector(`[data-segment-index="${index}"]`)?.focus();
	}

	function onKeydown(event, index) {
		if (event.target !== event.currentTarget) return;

		const enabled = $.get(choices).flatMap((choice, position) => choice.disabled ? [] : [position]);

		if (enabled.length === 0) return;

		const next = nextEnabledIndex(enabled, index, event.key);

		if (next === undefined) return;

		event.preventDefault();
		select(next);
		focusSegment(next);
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

	var div = root_3();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-segmented',
			'data-size': size(),
			role: 'radiogroup',
			'aria-labelledby': $$props.label ? labelId : undefined,
			style: $.get(inlineStyle),
			...$0,
			[$.CLASS]: { 'is-disabled': disabled() }
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-co2v51'
	);

	var node = $.child(div);

	{
		var consequent = ($$anchor) => {
			var span = root_1();
			var text = $.only_child(span, true);

			$.template_effect(() => {
				$.set_attribute(span, 'id', labelId);
				$.set_text(text, $$props.label);
			});

			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent);
		});
	}

	var div_1 = $.sibling(node, 2);

	$.each(div_1, 23, () => $.get(choices), (choice) => choice.value, ($$anchor, choice, index) => {
		var button = root_2();
		let classes;
		var text_1 = $.only_child(button, true);

		$.template_effect(() => {
			classes = $.set_class(button, 1, 'wx-segmented-option svelte-co2v51', null, classes, {
				'is-active': $.get(index) === $.get(selectedIndex),
				'is-disabled': $.get(choice).disabled
			});

			$.set_attribute(button, 'aria-checked', $.get(index) === $.get(selectedIndex));
			$.set_attribute(button, 'aria-disabled', $.get(choice).disabled ? "true" : undefined);
			$.set_attribute(button, 'tabindex', $.get(index) === $.get(focusIndex) ? 0 : -1);
			button.disabled = disabled() || $.get(choice).disabled;
			$.set_attribute(button, 'data-segment-index', $.get(index));
			$.set_attribute(button, 'data-value', $.get(choice).value);
			$.set_text(text_1, $.get(choice).label);
		});

		$.delegated('click', button, () => select($.get(index)));
		$.delegated('keydown', button, (event) => onKeydown(event, $.get(index)));
		$.append($$anchor, button);
	});

	$.reset(div_1);
	$.reset(div);
	$.bind_this(div, ($$value) => $.set(root, $$value), () => $.get(root));
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
