import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { safeFrameSrc } from "./href.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'src',
	'title',
	'height',
	'allow',
	'style',
	'width',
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

var root = $.from_html(`<iframe></iframe>`);

export default function Embed($$anchor, $$props) {
	$.push($$props, true);

	let src = $.prop($$props, 'src', 3, "about:blank"),
		title = $.prop($$props, 'title', 3, "嵌入内容"),
		height = $.prop($$props, 'height', 3, 360),
		rest = $.rest_props($$props, rest_excludes);

	/** 要加载的页面 URL（http/https 或同源路径）。 */
	/** iframe 的可访问名称。 */
	/** 高度（DIP）。 */
	/** iframe allow 属性（如 "clipboard-write; fullscreen"）。 */
	const inlineStyle = $.derived(() => styleDeclarationsOf($$props.style));

	// `javascript:` / `data:` 等危险 scheme 不能进 iframe；降级到空文档。
	const safeSrc = $.derived(() => safeFrameSrc(src()) ?? "about:blank");

	var iframe = root();

	$.attribute_effect(
		iframe,
		($0, $1) => ({
			...rest,
			class: 'wx-embed',
			src: $.get(safeSrc),
			title: title(),
			allow: $$props.allow,
			height: height(),
			loading: 'lazy',
			referrerpolicy: 'strict-origin-when-cross-origin',
			style: $0,
			...$1
		}),
		[
			() => joinDeclarations(
				$.get(inlineStyle),
				boxStyleOf({
					width: $$props.width,
					height: height(),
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
		'svelte-4qevkn'
	);

	$.replay_events(iframe);
	$.append($$anchor, iframe);
	$.pop();
}
