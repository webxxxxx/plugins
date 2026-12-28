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
	'label',
	'help',
	'error',
	'required',
	'children',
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

var root = $.from_html(`<span class="wx-field-required svelte-4qkugg" aria-hidden="true">*</span>`);
var root_1 = $.from_html(`<span class="wx-field-label svelte-4qkugg"> <!></span>`);
var root_2 = $.from_html(`<span class="wx-field-hint is-error svelte-4qkugg"> </span>`);
var root_3 = $.from_html(`<span class="wx-field-hint svelte-4qkugg"> </span>`);
var root_4 = $.from_html(`<div><!> <div class="wx-field-control svelte-4qkugg"><!></div> <!></div>`);

export default function Field($$anchor, $$props) {
	const /** 字段标签；渲染成 group 的可访问名。 */
	/** 辅助说明；有 error 时让位。 */
	/** 错误文案；非空即 aria-invalid。 */
	/** 只负责必填星号；控件自身的 required 请同步设置。 */
	/** 一个表单控件。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let required = $.prop($$props, 'required', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	const labelId = `wx-field-label-${instanceId}`;
	const helpId = `wx-field-help-${instanceId}`;
	const errorId = `wx-field-error-${instanceId}`;
	const hasError = $.derived(() => typeof $$props.error === "string" && $$props.error.trim() !== "");
	const hasHelp = $.derived(() => !$.get(hasError) && typeof $$props.help === "string" && $$props.help.trim() !== "");
	const describedBy = $.derived(() => $.get(hasError) ? errorId : $.get(hasHelp) ? helpId : undefined);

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

	const a11yAttrs = $.derived(() => accessibilityAttributes($$props.a11y));
	var div = root_4();

	$.attribute_effect(
		div,
		() => ({
			...rest,
			class: 'wx-field',
			'data-error': $.get(hasError),
			'data-required': required(),
			style: $.get(inlineStyle),
			...$.get(a11yAttrs),
			role: $.get(a11yAttrs)["role"] ?? "group",
			'aria-labelledby': $$props.label ? labelId : undefined,
			'aria-describedby': $.get(describedBy),
			'aria-invalid': $.get(hasError) ? "true" : undefined,
			[$.CLASS]: { 'is-invalid': $.get(hasError) }
		}),
		void 0,
		void 0,
		void 0,
		'svelte-4qkugg'
	);

	var node = $.child(div);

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

			$.template_effect(() => {
				$.set_attribute(span, 'id', labelId);
				$.set_text(text, $$props.label);
			});

			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($$props.label) $$render(consequent_1);
		});
	}

	var div_1 = $.sibling(node, 2);
	var node_2 = $.child(div_1);

	$.snippet(node_2, () => $$props.children ?? $.noop);
	$.reset(div_1);

	var node_3 = $.sibling(div_1, 2);

	{
		var consequent_2 = ($$anchor) => {
			var span_2 = root_2();
			var text_1 = $.only_child(span_2, true);

			$.template_effect(() => {
				$.set_attribute(span_2, 'id', errorId);
				$.set_text(text_1, $$props.error);
			});

			$.append($$anchor, span_2);
		};

		var consequent_3 = ($$anchor) => {
			var span_3 = root_3();
			var text_2 = $.only_child(span_3, true);

			$.template_effect(() => {
				$.set_attribute(span_3, 'id', helpId);
				$.set_text(text_2, $$props.help);
			});

			$.append($$anchor, span_3);
		};

		$.if(node_3, ($$render) => {
			if ($.get(hasError)) $$render(consequent_2); else if ($.get(hasHelp)) $$render(consequent_3, 1);
		});
	}

	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}
