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
	'label',
	'mode',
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

var root = $.from_html(`<span class="wx-datetime-label"> </span>`);
var root_1 = $.from_html(`<label><!> <input class="wx-datetime-input svelte-1ekdwit"/></label>`);

export default function DateTimeInput($$anchor, $$props) {
	$.push($$props, true);

	const INPUT_TYPE = { date: "date", time: "time", datetime: "datetime-local" };

	let value = $.prop($$props, 'value', 15, ""),
		mode = $.prop($$props, 'mode', 3, "date"),
		disabled = $.prop($$props, 'disabled', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 日期/时间字符串；双向绑定到 dataModel。 */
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

	var label_1 = root_1();

	$.attribute_effect(
		label_1,
		($0) => ({
			...rest,
			class: 'wx-datetime',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1ekdwit'
	);

	var node = $.child(label_1);

	{
		var consequent = ($$anchor) => {
			var span = root();
			var text = $.only_child(span, true);

			$.template_effect(() => $.set_text(text, $$props.label));
			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent);
		});
	}

	var input = $.sibling(node, 2);

	$.remove_input_defaults(input);
	$.reset(label_1);

	$.template_effect(() => {
		$.set_attribute(input, 'type', INPUT_TYPE[mode()] ?? "date");
		$.set_value(input, value());
		input.disabled = disabled();
	});

	$.delegated('input', input, (event) => {
		value(event.currentTarget.value);
		$$props.actions?.change?.({ value: event.currentTarget.value });
	});

	$.append($$anchor, label_1);
	$.pop();
}

$.delegate(['input']);
