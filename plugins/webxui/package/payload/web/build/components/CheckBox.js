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
	'name',
	'indeterminate',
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

var root = $.from_html(`<span class="wx-checkbox-label"> </span>`);
var root_1 = $.from_html(`<label><input class="wx-checkbox-input svelte-1hgg97t" type="checkbox"/> <!></label>`);

export default function CheckBox($$anchor, $$props) {
	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, false),
		indeterminate = $.prop($$props, 'indeterminate', 15, false),
		disabled = $.prop($$props, 'disabled', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 选中状态；双向绑定到 dataModel。 */
	/** 同组/表单提交标识；多组用不同 name。 */
	/** 半选态（如“全选”包含部分子项）；点击后清除。 */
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

	let inputElement = $.state(void 0);

	// indeterminate 只能经 DOM property 设置，没有对应的 HTML 属性。
	$.user_effect(() => {
		if ($.get(inputElement) !== undefined) $.get(inputElement).indeterminate = Boolean(indeterminate());
	});

	var label_1 = root_1();

	$.attribute_effect(
		label_1,
		($0) => ({
			...rest,
			class: 'wx-checkbox',
			style: $.get(inlineStyle),
			...$0,
			[$.CLASS]: { 'is-disabled': disabled() }
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1hgg97t'
	);

	var input = $.child(label_1);

	$.remove_input_defaults(input);
	$.bind_this(input, ($$value) => $.set(inputElement, $$value), () => $.get(inputElement));

	var node = $.sibling(input, 2);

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

	$.reset(label_1);

	$.template_effect(
		($0) => {
			$.set_attribute(input, 'name', $$props.name);
			$.set_checked(input, $0);
			$.set_attribute(input, 'aria-checked', indeterminate() ? "mixed" : undefined);
			input.disabled = disabled();
		},
		[() => Boolean(value())]
	);

	$.delegated('change', input, (event) => {
		indeterminate(false);
		value(event.currentTarget.checked);
		$$props.actions?.change?.({ value: event.currentTarget.checked });
	});

	$.append($$anchor, label_1);
	$.pop();
}

$.delegate(['change']);
