import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { safeHref } from "./href.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'label',
	'href',
	'target',
	'tone',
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

var root = $.from_html(`<a> </a>`);
var root_1 = $.from_html(`<span> </span>`);

export default function Link($$anchor, $$props) {
	$.push($$props, true);

	let label = $.prop($$props, 'label', 3, ""),
		href = $.prop($$props, 'href', 3, "#"),
		target = $.prop($$props, 'target', 3, "self"),
		tone = $.prop($$props, 'tone', 3, "default"),
		rest = $.rest_props($$props, rest_excludes);

	/** 链接文字。 */
	/** 目标 URL；站内跳转直接写页面路径。 */
	/** self = 当前页，blank = 新标签（自动带 noopener）。 */
	/** 语义色调。 */
	const isBlank = $.derived(() => target() === "blank");

	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));

	// 文档/agent 给的 href 一律走白名单；`javascript:`/`data:` 不渲染成可点击锚点。
	const safeLink = $.derived(() => safeHref(href()));

	const styleText = $.derived(() => joinDeclarations(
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

			$.attribute_effect(
				a,
				($0) => ({
					...rest,
					class: 'wx-link',
					href: $.get(safeLink),
					target: $.get(isBlank) ? "_blank" : undefined,
					rel: $.get(isBlank) ? "noopener noreferrer" : undefined,
					'data-tone': tone(),
					'data-target': target(),
					style: $.get(styleText),
					...$0
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-70onls'
			);

			var text = $.only_child(a, true);

			$.template_effect(() => $.set_text(text, label()));
			$.append($$anchor, a);
		};

		var alternate = ($$anchor) => {
			var span = root_1();

			$.attribute_effect(
				span,
				($0) => ({
					...rest,
					class: 'wx-link wx-link-blocked',
					'data-tone': tone(),
					'data-target': target(),
					'data-unsafe-href': 'true',
					style: $.get(styleText),
					...$0
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-70onls'
			);

			var text_1 = $.only_child(span, true);

			$.template_effect(() => $.set_text(text_1, label()));
			$.append($$anchor, span);
		};

		$.if(node, ($$render) => {
			if ($.get(safeLink) !== undefined) $$render(consequent); else $$render(alternate, -1);
		});
	}

	$.append($$anchor, fragment);
	$.pop();
}
