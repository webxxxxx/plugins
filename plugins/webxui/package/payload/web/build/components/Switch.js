import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { untrack } from "svelte";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'checked',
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

var root = $.from_html(`<span class="wx-switch-label svelte-1y2i4a0"> </span>`);
var root_1 = $.from_html(`<label><input/> <span class="wx-switch-track svelte-1y2i4a0" aria-hidden="true"><span class="wx-switch-thumb svelte-1y2i4a0"></span></span> <!></label>`);

export default function Switch($$anchor, $$props) {
	$.push($$props, true);

	let checked = $.prop($$props, 'checked', 15, false),
		disabled = $.prop($$props, 'disabled', 3, false),
		size = $.prop($$props, 'size', 3, "md"),
		rest = $.rest_props($$props, rest_excludes);

	/** 开关状态；双向绑定到 dataModel。 */
	/** 可见文字；点击文字同样切换。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	/**
	 * 视觉状态与受控 prop 分开：字面量 `checked` 在 A2UI 里是只读值（没有可写
	 * binding），如果直接拿 prop 画原生 checkbox，浏览器会自己翻转 DOM，导致
	 * 视觉 ON / `aria-checked` OFF。visual 让控件在本地保持自洽；能写 binding
	 * 时下面的 effect 会把它同步回受控值。
	 */
	let visual = $.state($.proxy(untrack(() => Boolean(checked()))));

	$.user_effect(() => {
		$.set(visual, Boolean(checked()), true);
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

	/** 原生 checkbox 不响应 Enter；Space 由浏览器自己切换。 */
	function handleKeydown(event) {
		if (event.key !== "Enter" || disabled()) return;

		event.preventDefault();
		toggle(!$.get(visual));
	}

	function toggle(next) {
		if (disabled() || next === $.get(visual)) return;

		$.set(visual, next, true);

		// 有 binding 时写回 dataModel；字面量由 svelte-a2ui 拒绝写入，visual
		// 仍保持本地切换，change 事件照常交给宿主。
		checked(next);

		$$props.actions?.change?.({ checked: next });
		$$props.actions?.action?.();
	}

	var label_1 = root_1();

	$.attribute_effect(
		label_1,
		() => ({
			...rest,
			class: 'wx-switch',
			'data-size': size(),
			style: $.get(inlineStyle),
			[$.CLASS]: { 'is-disabled': disabled() }
		}),
		void 0,
		void 0,
		void 0,
		'svelte-1y2i4a0'
	);

	var input = $.child(label_1);
	var event_handler = (event) => toggle(event.currentTarget.checked);

	$.attribute_effect(
		input,
		($0) => ({
			...$0,
			class: 'wx-switch-input',
			type: 'checkbox',
			role: 'switch',
			'aria-checked': $.get(visual),
			checked: $.get(visual),
			disabled: disabled(),
			onchange: event_handler,
			onkeydown: handleKeydown
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1y2i4a0',
		true
	);

	var node = $.sibling(input, 4);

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
	$.append($$anchor, label_1);
	$.pop();
}
