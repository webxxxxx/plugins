import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { safeHref } from "./href.js";
import { accessibilityAttributes } from "../a2ui/accessibility.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'children',
	'variant',
	'disabled',
	'weight',
	'actions',
	'onclick',
	'size',
	'loading',
	'href',
	'target',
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

var root = $.from_html(`<a><!></a>`);
var root_1 = $.from_html(`<span class="wx-button-spinner svelte-1ythfu8" aria-hidden="true"></span>`);
var root_2 = $.from_html(`<button><!> <!></button>`);

export default function Button($$anchor, $$props) {
	$.push($$props, true);

	let variant = $.prop($$props, 'variant', 3, "default"),
		disabled = $.prop($$props, 'disabled', 3, false),
		size = $.prop($$props, 'size', 3, "md"),
		loading = $.prop($$props, 'loading', 3, false),
		target = $.prop($$props, 'target', 3, "_self"),
		rest = $.rest_props($$props, rest_excludes);

	/** 控件尺寸：影响高度与左右内边距。 */
	/** 加载态：显示 spinner，并禁止点击。 */
	/** 有 href 时渲染成链接形态；不安全协议会被忽略，退回按钮。 */
	/** 链接打开方式；_blank 自动补 noopener noreferrer。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	const inlineStyle = $.derived(() => joinDeclarations(styleDeclarationsOf($$props.style), $$props.weight !== undefined && Number.isFinite($$props.weight) ? `flex-grow:${$$props.weight}` : ""));

	const link = $.derived(() => safeHref($$props.href));

	const box = $.derived(() => joinDeclarations(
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
	));

	var fragment = $.comment();
	var node = $.first_child(fragment);

	{
		var consequent = ($$anchor) => {
			var a = root();

			var event_handler = (event) => {
				$$props.onclick?.(event);
				$$props.actions?.action?.();
			};

			$.attribute_effect(
				a,
				($0) => ({
					...rest,
					...$0,
					class: `wx-button wx-button-${variant() ?? ''}`,
					'data-size': size(),
					style: $.get(box),
					href: $.get(link),
					target: target(),
					rel: target() === "_blank" ? "noopener noreferrer" : undefined,
					onclick: event_handler
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-1ythfu8'
			);

			var node_1 = $.child(a);

			$.snippet(node_1, () => $$props.children ?? $.noop);
			$.reset(a);
			$.append($$anchor, a);
		};

		var alternate = ($$anchor) => {
			var button = root_2();

			var event_handler_1 = (event) => {
				$$props.onclick?.(event);
				$$props.actions?.action?.();
			};

			$.attribute_effect(
				button,
				($0) => ({
					...rest,
					...$0,
					type: 'button',
					class: `wx-button wx-button-${variant() ?? ''}`,
					'data-size': size(),
					style: $.get(box),
					disabled: disabled() || loading(),
					'aria-busy': loading(),
					onclick: event_handler_1
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-1ythfu8'
			);

			var node_2 = $.child(button);

			{
				var consequent_1 = ($$anchor) => {
					var span = root_1();

					$.append($$anchor, span);
				};

				$.if(node_2, ($$render) => {
					if (loading()) $$render(consequent_1);
				});
			}

			var node_3 = $.sibling(node_2, 2);

			$.snippet(node_3, () => $$props.children ?? $.noop);
			$.reset(button);
			$.append($$anchor, button);
		};

		$.if(node, ($$render) => {
			if ($.get(link) !== undefined && !disabled() && !loading()) $$render(consequent); else $$render(alternate, -1);
		});
	}

	$.append($$anchor, fragment);
	$.pop();
}
