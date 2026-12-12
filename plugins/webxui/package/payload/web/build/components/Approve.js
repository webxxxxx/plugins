import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'children',
	'label',
	'disabled',
	'actions',
	'state',
	'note',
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

var root = $.from_html(`<span class="wx-approve-note"> </span>`);
var root_1 = $.from_html(`<section><div class="wx-approve-body svelte-1ve4c7n"><!> <!></div> <button type="button" class="wx-approve-action svelte-1ve4c7n"> </button></section>`);

export default function Approve($$anchor, $$props) {
	$.push($$props, true);

	let label = $.prop($$props, 'label', 3, "批准"),
		disabled = $.prop($$props, 'disabled', 3, false),
		state = $.prop($$props, 'state', 3, "idle"),
		rest = $.rest_props($$props, rest_excludes);

	/** 审批状态：非 idle 时按钮置灰并换文案。 */
	/** 状态说明（例如驳回原因）。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const resolvedLabel = $.derived(() => state() === "approved" ? "已通过" : state() === "rejected" ? "已驳回" : label());

	const isDone = $.derived(() => state() !== "idle");
	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));
	var section = root_1();

	$.attribute_effect(
		section,
		($0, $1) => ({
			...rest,
			class: 'wx-approve',
			...$0,
			'data-state': state(),
			style: $1
		}),
		[
			() => accessibilityAttributes($$props.a11y),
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
		'svelte-1ve4c7n'
	);

	var div = $.child(section);
	var node = $.child(div);

	$.snippet(node, () => $$props.children ?? $.noop);

	var node_1 = $.sibling(node, 2);

	{
		var consequent = ($$anchor) => {
			var span = root();
			var text = $.only_child(span, true);

			$.template_effect(() => $.set_text(text, $$props.note));
			$.append($$anchor, span);
		};

		$.if(node_1, ($$render) => {
			if ($$props.note) $$render(consequent);
		});
	}

	$.reset(div);

	var button = $.sibling(div, 2);
	var text_1 = $.only_child(button, true);

	$.reset(section);

	$.template_effect(() => {
		button.disabled = disabled() || $.get(isDone);
		$.set_text(text_1, $.get(resolvedLabel));
	});

	$.delegated('click', button, () => $$props.actions?.approve?.());
	$.append($$anchor, section);
	$.pop();
}

$.delegate(['click']);
