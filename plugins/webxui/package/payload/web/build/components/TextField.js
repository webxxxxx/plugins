import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import Icon from "webxui/components/Icon.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'label',
	'placeholder',
	'disabled',
	'readOnly',
	'required',
	'type',
	'name',
	'inputMode',
	'multiline',
	'rows',
	'maxLength',
	'minLength',
	'min',
	'max',
	'pattern',
	'autocomplete',
	'leadingIcon',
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

var root = $.from_html(`<span class="wx-field-required svelte-1v3tik3" aria-hidden="true">*</span>`);
var root_1 = $.from_html(`<span class="wx-field-label svelte-1v3tik3"> <!></span>`);
var root_2 = $.from_html(`<textarea></textarea>`);
var root_3 = $.from_html(`<span class="wx-input-leading svelte-1v3tik3" aria-hidden="true"><!></span>`);
var root_4 = $.from_html(`<span class="wx-input-wrap svelte-1v3tik3"><!> <input/></span>`);
var root_5 = $.from_html(`<span> </span>`);
var root_6 = $.from_html(`<label><!> <!> <!></label>`);

export default function TextField($$anchor, $$props) {
	const /** 只读：可聚焦、可复制，但不可编辑。 */
	/** 必填；同时设置原生 required 与 aria-required。 */
	/** 原生 input type；multiline 时忽略。 */
	/** 表单字段名。 */
	/** 软键盘/输入类型提示；不影响校验。 */
	/** 多行输入（渲染 textarea）。 */
	/** textarea 行数，默认 3。 */
	/** number/date 等原生 min。 */
	/** number/date 等原生 max。 */
	/** 原生 pattern（字符串形式）。 */
	/** 输入框左侧内置图标名（Icon 路径表）；单行输入生效。 */
	/** 辅助说明；有 error 时让位给错误文案。 */
	/** 错误文案；非空即错误态（aria-invalid + 红框）。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		disabled = $.prop($$props, 'disabled', 3, false),
		readOnly = $.prop($$props, 'readOnly', 3, false),
		required = $.prop($$props, 'required', 3, false),
		type = $.prop($$props, 'type', 3, "text"),
		multiline = $.prop($$props, 'multiline', 3, false),
		rows = $.prop($$props, 'rows', 3, 3),
		rest = $.rest_props($$props, rest_excludes);

	const hasError = $.derived(() => typeof $$props.error === "string" && $$props.error.trim() !== "");
	const hint = $.derived(() => $.get(hasError) ? $$props.error : $$props.helperText);
	const hasHint = $.derived(() => typeof $.get(hint) === "string" && $.get(hint).trim() !== "");
	const hintId = `wx-field-hint-${instanceId}`;
	const describedBy = $.derived(() => $.get(hasHint) ? hintId : undefined);
	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));

	// 控件类组件：命名类 ARIA（label/description）必须落在 input 上，
	// role/hidden 才是容器级语义。
	const a11yAttrs = $.derived(() => accessibilityAttributes($$props.a11y));

	const inputA11y = $.derived(() => Object.fromEntries(Object.entries($.get(a11yAttrs)).filter(([key]) => key === "aria-label" || key === "aria-description")));
	const fieldA11y = $.derived(() => Object.fromEntries(Object.entries($.get(a11yAttrs)).filter(([key]) => key !== "aria-label" && key !== "aria-description")));
	var label_1 = root_6();

	$.attribute_effect(
		label_1,
		($0) => ({
			...rest,
			class: 'wx-field',
			'data-error': $.get(hasError),
			style: $0,
			...$.get(fieldA11y)
		}),
		[
			() => joinDeclarations(
				$.get(inlineStyle),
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
			)
		],
		void 0,
		void 0,
		'svelte-1v3tik3'
	);

	var node = $.child(label_1);

	{
		var consequent_1 = ($$anchor) => {
			var span = root_1();
			var text = $.child(span, true);
			var node_1 = $.sibling(text);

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
			$.template_effect(() => $.set_text(text, $$props.label));
			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent_1);
		});
	}

	var node_2 = $.sibling(node, 2);

	{
		var consequent_2 = ($$anchor) => {
			var textarea = root_2();

			$.remove_textarea_child(textarea);

			var event_handler = (event) => $$props.actions?.change?.({ value: event.currentTarget.value });

			var event_handler_1 = (event) => {
				if (event.key !== "Enter" || !event.ctrlKey && !event.metaKey) return;

				event.preventDefault();
				$$props.actions?.submit?.({ value: value() });
			};

			$.attribute_effect(
				textarea,
				() => ({
					class: 'wx-input wx-textarea',
					placeholder: $$props.placeholder,
					disabled: disabled(),
					inputMode: $$props.inputMode,
					name: $$props.name,
					required: required(),
					readonly: readOnly(),
					rows: rows(),
					maxlength: $$props.maxLength,
					minlength: $$props.minLength,
					autocomplete: $$props.autocomplete,
					'aria-required': required() ? "true" : undefined,
					...$.get(inputA11y),
					'aria-invalid': $.get(hasError) ? "true" : undefined,
					'aria-describedby': $.get(describedBy),
					oninput: event_handler,
					onkeydown: event_handler_1
				}),
				void 0,
				void 0,
				void 0,
				'svelte-1v3tik3'
			);

			$.bind_value(textarea, value);
			$.append($$anchor, textarea);
		};

		var alternate = ($$anchor) => {
			var span_2 = root_4();
			var node_3 = $.child(span_2);

			{
				var consequent_3 = ($$anchor) => {
					var span_3 = root_3();
					var node_4 = $.child(span_3);

					Icon(node_4, {
						get name() {
							return $$props.leadingIcon;
						},
						width: 16,
						height: 16
					});

					$.reset(span_3);
					$.append($$anchor, span_3);
				};

				$.if(node_3, ($$render) => {
					if ($$props.leadingIcon) $$render(consequent_3);
				});
			}

			var input = $.sibling(node_3, 2);
			var event_handler_2 = (event) => $$props.actions?.change?.({ value: event.currentTarget.value });

			var event_handler_3 = (event) => {
				if (event.key !== "Enter") return;
				if (multiline() && !event.ctrlKey && !event.metaKey) return;

				event.preventDefault();
				$$props.actions?.submit?.({ value: value() });
			};

			$.attribute_effect(
				input,
				() => ({
					class: 'wx-input',
					type: type(),
					placeholder: $$props.placeholder,
					disabled: disabled(),
					inputMode: $$props.inputMode,
					name: $$props.name,
					required: required(),
					readonly: readOnly(),
					maxlength: $$props.maxLength,
					minlength: $$props.minLength,
					min: $$props.min,
					max: $$props.max,
					pattern: $$props.pattern,
					autocomplete: $$props.autocomplete,
					'aria-required': required() ? "true" : undefined,
					...$.get(inputA11y),
					'aria-invalid': $.get(hasError) ? "true" : undefined,
					'aria-describedby': $.get(describedBy),
					oninput: event_handler_2,
					onkeydown: event_handler_3,
					[$.CLASS]: { 'has-leading-icon': $$props.leadingIcon !== undefined }
				}),
				void 0,
				void 0,
				void 0,
				'svelte-1v3tik3',
				true
			);

			$.reset(span_2);
			$.bind_value(input, value);
			$.append($$anchor, span_2);
		};

		$.if(node_2, ($$render) => {
			if (multiline()) $$render(consequent_2); else $$render(alternate, -1);
		});
	}

	var node_5 = $.sibling(node_2, 2);

	{
		var consequent_4 = ($$anchor) => {
			var span_4 = root_5();
			let classes;
			var text_1 = $.only_child(span_4, true);

			$.template_effect(() => {
				classes = $.set_class(span_4, 1, 'wx-field-hint svelte-1v3tik3', null, classes, { 'is-error': $.get(hasError) });
				$.set_attribute(span_4, 'id', hintId);
				$.set_text(text_1, $.get(hint));
			});

			$.append($$anchor, span_4);
		};

		$.if(node_5, ($$render) => {
			if ($.get(hint)) $$render(consequent_4);
		});
	}

	$.reset(label_1);
	$.append($$anchor, label_1);
	$.pop();
}
