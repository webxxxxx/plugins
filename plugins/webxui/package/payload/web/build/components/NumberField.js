import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { splitControlAccessibility } from "./form-a11y.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'min',
	'max',
	'step',
	'integer',
	'label',
	'placeholder',
	'disabled',
	'readOnly',
	'required',
	'name',
	'helperText',
	'error',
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

var root = $.from_html(`<span class="wx-number-required svelte-1t8jcix" aria-hidden="true">*</span>`);
var root_1 = $.from_html(`<span class="wx-number-label svelte-1t8jcix"> <!></span>`);
var root_2 = $.from_html(`<span> </span>`);
var root_3 = $.from_html(`<div><!> <div class="wx-number-control svelte-1t8jcix"><button type="button" class="wx-number-step svelte-1t8jcix" data-number-step="-1" aria-label="减少"><span aria-hidden="true">−</span></button> <input/> <button type="button" class="wx-number-step svelte-1t8jcix" data-number-step="1" aria-label="增加"><span aria-hidden="true">+</span></button></div> <!></div>`);

export default function NumberField($$anchor, $$props) {
	const /** 当前值；双向绑定到 dataModel。 */
	/** 步进按钮/上下键的步长，默认 1。 */
	/** 只允许整数；输入与步进都取整。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, 0),
		step = $.prop($$props, 'step', 3, 1),
		integer = $.prop($$props, 'integer', 3, false),
		disabled = $.prop($$props, 'disabled', 3, false),
		readOnly = $.prop($$props, 'readOnly', 3, false),
		required = $.prop($$props, 'required', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	const labelId = `wx-number-label-${instanceId}`;
	const hintId = `wx-number-hint-${instanceId}`;
	const hasError = $.derived(() => typeof $$props.error === "string" && $$props.error.trim() !== "");
	const hint = $.derived(() => $.get(hasError) ? $$props.error : $$props.helperText);
	const hasHint = $.derived(() => typeof $.get(hint) === "string" && $.get(hint).trim() !== "");
	const describedBy = $.derived(() => $.get(hasHint) ? hintId : undefined);
	const lower = $.derived(() => typeof $$props.min === "number" && Number.isFinite($$props.min) ? $$props.min : undefined);
	const upper = $.derived(() => typeof $$props.max === "number" && Number.isFinite($$props.max) ? $$props.max : undefined);
	const stepValue = $.derived(() => typeof step() === "number" && Number.isFinite(step()) && step() !== 0 ? Math.abs(step()) : 1);
	const a11yParts = $.derived(() => splitControlAccessibility($$props.a11y));

	function clamp(input) {
		let next = Number.isFinite(input) ? input : 0;

		if (integer()) next = Math.round(next);
		if ($.get(lower) !== undefined) next = Math.max($.get(lower), next);
		if ($.get(upper) !== undefined) next = Math.min($.get(upper), next);
		if (integer()) next = Math.round(next);

		return next;
	}

	let text = $.state($.proxy(String(clamp(value()))));
	let focused = $.state(false);

	// 外部改 value（绑定写回/步进）时同步输入框；输入过程中不打断 "1." / "-" / 超范围中间态。
	$.user_effect(() => {
		const next = clamp(value());

		if (!$.get(focused) && Number($.get(text)) !== next) $.set(text, String(next), true);
	});

	function emit(next) {
		const normalized = clamp(next);

		$.set(text, String(normalized), true);

		if (normalized === value()) return;

		value(normalized);
		$$props.actions?.change?.({ value: normalized });
	}

	function stepBy(direction) {
		if (disabled() || readOnly()) return;

		const next = Number((clamp(value()) + direction * $.get(stepValue)).toFixed(10));

		emit(next);
	}

	const atMin = $.derived(() => $.get(lower) !== undefined && clamp(value()) <= $.get(lower));
	const atMax = $.derived(() => $.get(upper) !== undefined && clamp(value()) >= $.get(upper));

	function onInput(event) {
		const raw = event.currentTarget.value;

		$.set(text, raw, true);

		if (raw.trim() === "" || raw === "-" || raw === ".") return;

		const parsed = Number(raw);

		if (!Number.isFinite(parsed)) return;

		const next = clamp(parsed);

		if (next === value()) return;

		value(next);
		$$props.actions?.change?.({ value: next });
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
		() => ({
			...rest,
			class: 'wx-number',
			'data-error': $.get(hasError),
			'data-number-integer': integer(),
			style: $.get(inlineStyle),
			...$.get(a11yParts).field,
			[$.CLASS]: { 'is-disabled': disabled() }
		}),
		void 0,
		void 0,
		void 0,
		'svelte-1t8jcix'
	);

	var node = $.child(div);

	{
		var consequent_1 = ($$anchor) => {
			var span = root_1();
			var text_1 = $.child(span, true);
			var node_1 = $.sibling(text_1);

			{
				var consequent = ($$anchor) => {
					var span_1 = root();

					$.append($$anchor, span_1);
				};

				$.if(node_1, ($$render) => {
					if (required()) $$render(consequent);
				});
			}

			$.reset(span);

			$.template_effect(() => {
				$.set_attribute(span, 'id', labelId);
				$.set_text(text_1, $$props.label);
			});

			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent_1);
		});
	}

	var div_1 = $.sibling(node, 2);
	var button = $.child(div_1);
	var input_1 = $.sibling(button, 2);

	var event_handler = () => {
		$.set(focused, true);
	};

	var event_handler_1 = () => {
		$.set(focused, false);
		$.set(text, String(clamp(value())), true);
	};

	var event_handler_2 = (event) => {
		if (event.key === "ArrowUp") {
			event.preventDefault();
			stepBy(1);
		} else if (event.key === "ArrowDown") {
			event.preventDefault();
			stepBy(-1);
		}
	};

	$.attribute_effect(
		input_1,
		() => ({
			class: 'wx-number-input',
			type: 'number',
			placeholder: $$props.placeholder,
			name: $$props.name,
			required: required(),
			readonly: readOnly(),
			min: $.get(lower),
			max: $.get(upper),
			step: $.get(stepValue),
			inputmode: integer() ? "numeric" : "decimal",
			value: $.get(text),
			'aria-labelledby': $$props.label ? labelId : undefined,
			'aria-required': required() ? "true" : undefined,
			'aria-invalid': $.get(hasError) ? "true" : undefined,
			'aria-describedby': $.get(describedBy),
			...$.get(a11yParts).input,
			disabled: disabled(),
			oninput: onInput,
			onfocus: event_handler,
			onblur: event_handler_1,
			onkeydown: event_handler_2
		}),
		void 0,
		void 0,
		void 0,
		'svelte-1t8jcix',
		true
	);

	var button_1 = $.sibling(input_1, 2);

	$.reset(div_1);

	var node_2 = $.sibling(div_1, 2);

	{
		var consequent_2 = ($$anchor) => {
			var span_2 = root_2();
			let classes;
			var text_2 = $.only_child(span_2, true);

			$.template_effect(() => {
				classes = $.set_class(span_2, 1, 'wx-number-hint svelte-1t8jcix', null, classes, { 'is-error': $.get(hasError) });
				$.set_attribute(span_2, 'id', hintId);
				$.set_text(text_2, $.get(hint));
			});

			$.append($$anchor, span_2);
		};

		$.if(node_2, ($$render) => {
			if ($.get(hasHint)) $$render(consequent_2);
		});
	}

	$.reset(div);

	$.template_effect(() => {
		button.disabled = disabled() || readOnly() || $.get(atMin);
		button_1.disabled = disabled() || readOnly() || $.get(atMax);
	});

	$.delegated('click', button, () => stepBy(-1));
	$.delegated('click', button_1, () => stepBy(1));
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click']);
