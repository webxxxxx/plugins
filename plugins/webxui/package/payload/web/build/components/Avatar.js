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
	'src',
	'alt',
	'fallback',
	'size',
	'shape',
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

var root = $.from_html(`<img class="wx-avatar-image svelte-1tb393t" alt="" loading="lazy" decoding="async"/>`);
var root_1 = $.from_html(`<span class="wx-avatar-fallback svelte-1tb393t" aria-hidden="true"> </span>`);
var root_2 = $.from_html(`<span><!></span>`);

export default function Avatar($$anchor, $$props) {
	$.push($$props, true);

	let src = $.prop($$props, 'src', 3, ""),
		alt = $.prop($$props, 'alt', 3, ""),
		fallback = $.prop($$props, 'fallback', 3, ""),
		size = $.prop($$props, 'size', 3, "md"),
		shape = $.prop($$props, 'shape', 3, "circle"),
		rest = $.rest_props($$props, rest_excludes);

	/** 图片地址；空串直接走回退。 */
	/** 读屏名；也用于生成回退首字母。 */
	/** 回退文字；优先于 alt。 */
	let failed = $.state(false);

	// 换 src 时重新尝试加载。
	$.user_effect(() => {
		src();
		$.set(failed, false);
	});

	const label = $.derived(() => alt() !== "" ? alt() : fallback() !== "" ? fallback() : "头像");
	const fallbackText = $.derived(() => fallback() !== "" ? fallback() : initialsOf(alt()));

	function initialsOf(input) {
		const parts = input.trim().split(/\s+/).filter(Boolean);
		const first = parts[0]?.[0] ?? "";
		const second = parts.length > 1 ? parts[1]?.[0] ?? "" : "";
		const text = `${first}${second}`.trim();

		return text === "" ? "?" : text.toUpperCase();
	}

	const showImage = $.derived(() => src() !== "" && !$.get(failed));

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

	var span = root_2();

	$.attribute_effect(
		span,
		($0) => ({
			...rest,
			class: 'wx-avatar',
			'data-size': size(),
			'data-shape': shape(),
			role: 'img',
			'aria-label': $.get(label),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1tb393t'
	);

	var node = $.child(span);

	{
		var consequent = ($$anchor) => {
			var img = root();

			$.template_effect(() => $.set_attribute(img, 'src', src()));

			$.event('error', img, () => {
				$.set(failed, true);
			});

			$.replay_events(img);
			$.append($$anchor, img);
		};

		var alternate = ($$anchor) => {
			var span_1 = root_1();
			var text_1 = $.only_child(span_1, true);

			$.template_effect(() => $.set_text(text_1, $.get(fallbackText)));
			$.append($$anchor, span_1);
		};

		$.if(node, ($$render) => {
			if ($.get(showImage)) $$render(consequent); else $$render(alternate, -1);
		});
	}

	$.reset(span);
	$.append($$anchor, span);
	$.pop();
}
