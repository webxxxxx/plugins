import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { normalizeChoices } from "./choices.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'options',
	'name',
	'label',
	'disabled',
	'direction',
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

var root = $.from_html(`<legend class="wx-radio-legend svelte-ywoyi2"> </legend>`);
var root_1 = $.from_html(`<label><input class="wx-radio-input svelte-ywoyi2" type="radio"/> <span class="wx-radio-label svelte-ywoyi2"> </span></label>`);
var root_2 = $.from_html(`<fieldset><!> <div class="wx-radio-options svelte-ywoyi2"></div></fieldset>`);

export default function RadioGroup($$anchor, $$props) {
	const /** 选中值；双向绑定到 dataModel。 */
	/** 选项：`{ label, value }[]` 或纯字符串数组。 */
	/** 组名；同名 radio 互斥，多组用不同 name 区分。 */
	/** 组标题（fieldset legend）。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	// Svelte 的组件实例 id：SSR/客户端/HMR 都稳定，不依赖模块级计数器顺序。
	instanceId = $.props_id();

	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		options = $.prop($$props, 'options', 19, () => []),
		disabled = $.prop($$props, 'disabled', 3, false),
		direction = $.prop($$props, 'direction', 3, "vertical"),
		rest = $.rest_props($$props, rest_excludes);

	const choices = $.derived(() => normalizeChoices(options()));
	const fallbackName = `wx-radio-${instanceId}`;
	const groupName = $.derived(() => $$props.name ?? fallbackName);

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

	function select(next) {
		if (disabled() || value() === next) return;

		value(next);
		$$props.actions?.change?.({ value: next });
	}

	var fieldset = root_2();

	$.attribute_effect(
		fieldset,
		($0) => ({
			...rest,
			class: 'wx-radio-group',
			role: 'radiogroup',
			'aria-orientation': direction(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-ywoyi2'
	);

	var node = $.child(fieldset);

	{
		var consequent = ($$anchor) => {
			var legend = root();
			var text = $.only_child(legend, true);

			$.template_effect(() => $.set_text(text, $$props.label));
			$.append($$anchor, legend);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent);
		});
	}

	var div = $.sibling(node, 2);

	$.each(div, 21, () => $.get(choices), (choice) => choice.value, ($$anchor, choice) => {
		var label_1 = root_1();
		let classes;
		var input = $.child(label_1);

		$.remove_input_defaults(input);

		var span = $.sibling(input, 2);
		var text_1 = $.only_child(span, true);

		$.reset(label_1);

		$.template_effect(() => {
			classes = $.set_class(label_1, 1, 'wx-radio svelte-ywoyi2', null, classes, { 'is-disabled': disabled() || $.get(choice).disabled });
			$.set_attribute(input, 'name', $.get(groupName));
			$.set_value(input, $.get(choice).value);
			$.set_checked(input, value() === $.get(choice).value);
			input.disabled = disabled() || $.get(choice).disabled;
			$.set_text(text_1, $.get(choice).label);
		});

		$.delegated('change', input, () => select($.get(choice).value));
		$.append($$anchor, label_1);
	});

	$.reset(div);
	$.reset(fieldset);
	$.template_effect(() => $.set_attribute(div, 'data-direction', direction()));
	$.append($$anchor, fieldset);
	$.pop();
}

$.delegate(['change']);
