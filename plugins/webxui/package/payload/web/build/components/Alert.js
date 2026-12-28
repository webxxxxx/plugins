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
	'tone',
	'title',
	'description',
	'closable',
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

var root = $.from_html(`<p class="wx-alert-title svelte-4he0eq"> </p>`);
var root_1 = $.from_html(`<p class="wx-alert-description svelte-4he0eq"> </p>`);
var root_2 = $.from_html(`<button type="button" class="wx-alert-close svelte-4he0eq" aria-label="关闭提示" data-alert-close="">×</button>`);
var root_3 = $.from_html(`<section><div class="wx-alert-body"><!> <!></div> <!></section>`);

export default function Alert($$anchor, $$props) {
	$.push($$props, true);

	let tone = $.prop($$props, 'tone', 3, "info"),
		title = $.prop($$props, 'title', 3, ""),
		description = $.prop($$props, 'description', 3, ""),
		closable = $.prop($$props, 'closable', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 语义色调：info / success / warning / danger。 */
	/** 显示关闭按钮；关闭后派发 close 事件。 */
	let closed = $.state(false);

	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));
	var fragment = $.comment();
	var node = $.first_child(fragment);

	{
		var consequent_3 = ($$anchor) => {
			var section = root_3();

			$.attribute_effect(
				section,
				($0, $1) => ({
					...rest,
					class: 'wx-alert',
					role: 'alert',
					'data-tone': tone(),
					style: $0,
					...$1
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
					),
					() => accessibilityAttributes($$props.a11y)
				],
				void 0,
				void 0,
				'svelte-4he0eq'
			);

			var div = $.child(section);
			var node_1 = $.child(div);

			{
				var consequent = ($$anchor) => {
					var p = root();
					var text = $.only_child(p, true);

					$.template_effect(() => $.set_text(text, title()));
					$.append($$anchor, p);
				};

				$.if(node_1, ($$render) => {
					if (title() !== "") $$render(consequent);
				});
			}

			var node_2 = $.sibling(node_1, 2);

			{
				var consequent_1 = ($$anchor) => {
					var p_1 = root_1();
					var text_1 = $.only_child(p_1, true);

					$.template_effect(() => $.set_text(text_1, description()));
					$.append($$anchor, p_1);
				};

				$.if(node_2, ($$render) => {
					if (description() !== "") $$render(consequent_1);
				});
			}

			$.reset(div);

			var node_3 = $.sibling(div, 2);

			{
				var consequent_2 = ($$anchor) => {
					var button = root_2();

					$.delegated('click', button, () => {
						$.set(closed, true);
						$$props.actions?.close?.({});
					});

					$.append($$anchor, button);
				};

				$.if(node_3, ($$render) => {
					if (closable()) $$render(consequent_2);
				});
			}

			$.reset(section);
			$.append($$anchor, section);
		};

		$.if(node, ($$render) => {
			if (!$.get(closed)) $$render(consequent_3);
		});
	}

	$.append($$anchor, fragment);
	$.pop();
}

$.delegate(['click']);
