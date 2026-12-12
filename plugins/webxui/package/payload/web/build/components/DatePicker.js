import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import Calendar from "webxui/components/Calendar.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'min',
	'max',
	'placeholder',
	'disabled',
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

var root = $.from_html(`<div class="wx-date-panel svelte-90eek6" role="dialog" aria-label="选择日期" data-date-panel=""><!></div>`);
var root_1 = $.from_html(`<div><button type="button" class="wx-date-trigger svelte-90eek6" aria-haspopup="dialog" data-date-trigger=""><span> </span></button> <!></div>`);

export default function DatePicker($$anchor, $$props) {
	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		placeholder = $.prop($$props, 'placeholder', 3, "选择日期"),
		disabled = $.prop($$props, 'disabled', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	let open = $.state(false);
	let wrapper = $.state(void 0);

	$.user_effect(() => {
		if (!$.get(open)) return;

		const onPointerDown = (event) => {
			if (!(event.target instanceof Node)) return;
			if ($.get(wrapper)?.contains(event.target) === true) return;

			$.set(open, false);
		};

		const onKeydown = (event) => {
			if (event.key === "Escape") $.set(open, false);
		};

		document.addEventListener("pointerdown", onPointerDown);
		window.addEventListener("keydown", onKeydown);

		return () => {
			document.removeEventListener("pointerdown", onPointerDown);
			window.removeEventListener("keydown", onKeydown);
		};
	});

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
			class: 'wx-date-picker',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-90eek6'
	);

	var button = $.child(div);
	var span = $.child(button);
	let classes;
	var text = $.only_child(span, true);

	$.reset(button);

	var node = $.sibling(button, 2);

	{
		var consequent = ($$anchor) => {
			var div_1 = root();
			var node_1 = $.child(div_1);

			Calendar(node_1, {
				get min() {
					return $$props.min;
				},

				get max() {
					return $$props.max;
				},

				actions: {
					change: (context) => {
						$.set(open, false);
						$$props.actions?.change?.(context);
					}
				},

				get value() {
					return value();
				},

				set value($$value) {
					value($$value);
				}
			});

			$.reset(div_1);
			$.append($$anchor, div_1);
		};

		$.if(node, ($$render) => {
			if ($.get(open)) $$render(consequent);
		});
	}

	$.reset(div);
	$.bind_this(div, ($$value) => $.set(wrapper, $$value), () => $.get(wrapper));

	$.template_effect(() => {
		button.disabled = disabled();
		$.set_attribute(button, 'aria-expanded', $.get(open));
		classes = $.set_class(span, 1, 'svelte-90eek6', null, classes, { 'is-placeholder': value() === "" });
		$.set_text(text, value() === "" ? placeholder() : value());
	});

	$.delegated('click', button, () => $.set(open, !$.get(open)));
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click']);
