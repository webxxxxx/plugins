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
	'label',
	'placeholder',
	'clearable',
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

var root = $.from_html(`<span class="wx-choice-label"> </span>`);
var root_1 = $.from_html(`<option disabled="" selected=""> </option>`);
var root_2 = $.from_html(`<option> </option>`);
var root_3 = $.from_html(`<select class="wx-choice-select svelte-1sqn7c9" multiple=""><!><!></select>`);
var root_4 = $.from_html(`<select class="wx-choice-select svelte-1sqn7c9"><!><!><!></select>`);
var root_5 = $.from_html(`<label><!> <!></label>`);

export default function ChoicePicker($$anchor, $$props) {
	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		options = $.prop($$props, 'options', 19, () => []),
		placeholder = $.prop($$props, 'placeholder', 3, "请选择"),
		clearable = $.prop($$props, 'clearable', 3, false),
		disabled = $.prop($$props, 'disabled', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 选中值；数组表示多选（multiple 时）。 */
	/** 选项：`{ label, value, disabled? }` 数组，或纯字符串数组。 */
	/** 单选空值提示；空串表示不显示占位项。 */
	/** 允许把单选重置回空值（占位项可选中）。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const choices = $.derived(() => normalizeChoices(options()));

	const multiple = $.derived(() => Array.isArray(value()));

	const selected = $.derived(() => Array.isArray(value())
		? value().map(String)
		: [typeof value() === "string" ? value() : ""]);

	/** 当前值不在 options 里时保留并显示原值，避免 select 变成空白。 */
	const unknownValue = $.derived(() => {
		const current = $.get(selected)[0];

		if ($.get(multiple) || current === undefined || current === "" || $.get(choices).some((choice) => choice.value === current)) {
			return undefined;
		}

		return current;
	});

	/** 多选同理：旧的未知值各自保留一个禁用项，不让它们悄悄消失。 */
	const unknownValues = $.derived(() => $.get(multiple)
		? [...new Set($.get(selected))].filter((entry) => entry !== "" && !$.get(choices).some((choice) => choice.value === entry))
		: []);

	function selectSingle(next) {
		value(next);
		$$props.actions?.change?.({ value: next });
	}

	function selectMultiple(next) {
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

	var label_1 = root_5();

	$.attribute_effect(
		label_1,
		($0) => ({
			...rest,
			class: 'wx-choice',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1sqn7c9'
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

	var node_1 = $.sibling(node, 2);

	{
		var consequent_1 = ($$anchor) => {
			var select = root_3();
			var node_2 = $.child(select);

			$.each(node_2, 16, () => $.get(unknownValues), (unknown) => unknown, ($$anchor, unknown) => {
				var option_1 = root_1();
				var text_1 = $.only_child(option_1, true);
				var option_1_value = {};

				$.template_effect(() => {
					$.set_text(text_1, unknown);

					if (option_1_value !== (option_1_value = unknown)) {
						option_1.value = (option_1.__value = option_1_value) ?? '';
					}
				});

				$.append($$anchor, option_1);
			});

			var node_3 = $.sibling(node_2);

			$.each(node_3, 17, () => $.get(choices), (choice) => choice.value, ($$anchor, choice) => {
				var option_2 = root_2();
				var text_2 = $.only_child(option_2, true);
				var option_2_value = {};

				$.template_effect(() => {
					option_2.disabled = $.get(choice).disabled;
					$.set_text(text_2, $.get(choice).label);

					if (option_2_value !== (option_2_value = $.get(choice).value)) {
						option_2.value = (option_2.__value = option_2_value) ?? '';
					}
				});

				$.append($$anchor, option_2);
			});

			$.reset(select);

			var select_value;

			$.init_select(select);

			$.template_effect(() => {
				select.disabled = disabled();
				$.set_attribute(select, 'aria-label', $$props.label);

				if (select_value !== (select_value = $.get(selected))) {
					(
						select.value = (select.__value = select_value) ?? '',
						$.select_option(select, select_value)
					);
				}
			});

			$.delegated('change', select, (event) => {
				selectMultiple([...event.currentTarget.selectedOptions].map((option) => option.value));
			});

			$.append($$anchor, select);
		};

		var alternate = ($$anchor) => {
			var select_1 = root_4();
			var node_4 = $.child(select_1);

			{
				var consequent_2 = ($$anchor) => {
					var option_3 = root_2();
					var text_3 = $.only_child(option_3, true);

					option_3.value = option_3.__value = '';

					$.template_effect(() => {
						option_3.disabled = !clearable();
						$.set_selected(option_3, $.get(selected)[0] === "" || $.get(selected)[0] === undefined);
						$.set_text(text_3, placeholder());
					});

					$.append($$anchor, option_3);
				};

				$.if(node_4, ($$render) => {
					if (placeholder() !== "") $$render(consequent_2);
				});
			}

			var node_5 = $.sibling(node_4);

			{
				var consequent_3 = ($$anchor) => {
					var option_4 = root_1();
					var text_4 = $.only_child(option_4, true);
					var option_4_value = {};

					$.template_effect(() => {
						$.set_text(text_4, $.get(unknownValue));

						if (option_4_value !== (option_4_value = $.get(unknownValue))) {
							option_4.value = (option_4.__value = option_4_value) ?? '';
						}
					});

					$.append($$anchor, option_4);
				};

				$.if(node_5, ($$render) => {
					if ($.get(unknownValue) !== undefined) $$render(consequent_3);
				});
			}

			var node_6 = $.sibling(node_5);

			$.each(node_6, 17, () => $.get(choices), (choice) => choice.value, ($$anchor, choice) => {
				var option_5 = root_2();
				var text_5 = $.only_child(option_5, true);
				var option_5_value = {};

				$.template_effect(() => {
					$.set_selected(option_5, $.get(selected)[0] === $.get(choice).value);
					option_5.disabled = $.get(choice).disabled;
					$.set_text(text_5, $.get(choice).label);

					if (option_5_value !== (option_5_value = $.get(choice).value)) {
						option_5.value = (option_5.__value = option_5_value) ?? '';
					}
				});

				$.append($$anchor, option_5);
			});

			$.reset(select_1);

			var select_1_value;

			$.init_select(select_1);

			$.template_effect(() => {
				select_1.disabled = disabled();
				$.set_attribute(select_1, 'aria-label', $$props.label);

				if (select_1_value !== (select_1_value = $.get(selected)[0] ?? "")) {
					(
						select_1.value = (select_1.__value = select_1_value) ?? '',
						$.select_option(select_1, select_1_value)
					);
				}
			});

			$.delegated('change', select_1, (event) => selectSingle(event.currentTarget.value));
			$.append($$anchor, select_1);
		};

		$.if(node_1, ($$render) => {
			if ($.get(multiple)) $$render(consequent_1); else $$render(alternate, -1);
		});
	}

	$.reset(label_1);
	$.append($$anchor, label_1);
	$.pop();
}

$.delegate(['change']);
