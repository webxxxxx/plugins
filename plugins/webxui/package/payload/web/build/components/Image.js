import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { trapTabKey } from "./focus.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'src',
	'alt',
	'fit',
	'preview',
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

var root = $.from_html(`<div><span class="wx-image-placeholder" aria-hidden="true">图片</span></div>`);
var root_1 = $.from_html(`<button><img class="wx-image svelte-4pwf6j" loading="lazy" decoding="async"/></button>`);
var root_2 = $.from_html(`<img/>`);
var root_3 = $.from_html(`<div class="wx-image-lightbox svelte-4pwf6j" role="dialog" aria-modal="true" tabindex="-1" data-image-lightbox=""><button type="button" class="wx-image-close svelte-4pwf6j" aria-label="关闭预览">×</button> <button type="button" class="wx-image-zoom svelte-4pwf6j"><img/></button></div>`);
var root_4 = $.from_html(`<!> <!>`, 1);

export default function Image($$anchor, $$props) {
	$.push($$props, true);

	let src = $.prop($$props, 'src', 3, ""),
		alt = $.prop($$props, 'alt', 3, ""),
		fit = $.prop($$props, 'fit', 3, "cover"),
		preview = $.prop($$props, 'preview', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	/** 图片地址；空串时渲染占位块而不是坏图。 */
	/** 填充方式：cover 裁切 / contain 完整显示。 */
	/** 点击放大预览；Esc/背景/关闭按钮退出。 */
	/** 受控样式子集；见 `src/a2ui/style.ts`。 */
	/** `@accessibility` 信封键：映射成 ARIA 属性。 */
	let open = $.state(false);

	let zoomed = $.state(false);
	let lightbox = $.state(void 0);
	let closeButton = $.state(void 0);

	$.user_effect(() => {
		if (!$.get(open)) return;

		const previous = document.activeElement;

		$.set(zoomed, false);
		$.get(closeButton)?.focus();

		const onKeydown = (event) => {
			if (event.key === "Escape") $.set(open, false);
		};

		window.addEventListener("keydown", onKeydown);

		return () => {
			window.removeEventListener("keydown", onKeydown);

			if (previous instanceof HTMLElement) previous.focus();
		};
	});

	const interactive = $.derived(() => $$props.actions?.action !== undefined);

	const inlineStyle = $.derived(() => joinDeclarations(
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
		}),
		styleDeclarationsOf($$props.style)
	));

	var fragment = root_4();
	var node = $.first_child(fragment);

	{
		var consequent = ($$anchor) => {
			var div = root();

			$.attribute_effect(
				div,
				($0) => ({
					...rest,
					class: 'wx-image wx-image-empty',
					role: 'img',
					'aria-label': alt() === "" ? "图片" : alt(),
					'data-empty': 'true',
					style: $.get(inlineStyle),
					...$0
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-4pwf6j'
			);

			$.append($$anchor, div);
		};

		var consequent_1 = ($$anchor) => {
			var button = root_1();
			var event_handler = () => $.set(open, true);

			$.attribute_effect(
				button,
				($0) => ({
					...rest,
					type: 'button',
					class: 'wx-image wx-image-trigger',
					'aria-label': alt() === "" ? "放大图片" : `放大：${alt()}`,
					style: $.get(inlineStyle),
					'data-preview-trigger': true,
					onclick: event_handler,
					...$0
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-4pwf6j'
			);

			var img = $.only_child(button);

			$.template_effect(() => {
				$.set_attribute(img, 'src', src());
				$.set_attribute(img, 'alt', alt());
				$.set_attribute(img, 'data-fit', fit());
			});

			$.append($$anchor, button);
		};

		var alternate = ($$anchor) => {
			var img_1 = root_2();

			$.attribute_effect(
				img_1,
				($0) => ({
					...rest,
					class: 'wx-image',
					src: src(),
					alt: alt(),
					loading: 'lazy',
					decoding: 'async',
					style: $.get(inlineStyle),
					'data-fit': fit(),
					role: $.get(interactive) ? "button" : undefined,
					tabindex: $.get(interactive) ? 0 : undefined,
					onclick: $.get(interactive) ? () => $$props.actions?.action?.() : undefined,
					onkeydown: $.get(interactive)
						? (event) => {
							if (event.key === "Enter" || event.key === " ") {
								event.preventDefault();
								$$props.actions?.action?.();
							}
						}
						: undefined,
					...$0
				}),
				[() => accessibilityAttributes($$props.a11y)],
				void 0,
				void 0,
				'svelte-4pwf6j'
			);

			$.replay_events(img_1);
			$.append($$anchor, img_1);
		};

		$.if(node, ($$render) => {
			if (src() === "") $$render(consequent); else if (preview()) $$render(consequent_1, 1); else $$render(alternate, -1);
		});
	}

	var node_1 = $.sibling(node, 2);

	{
		var consequent_2 = ($$anchor) => {
			var div_1 = root_3();
			var button_1 = $.child(div_1);

			$.bind_this(button_1, ($$value) => $.set(closeButton, $$value), () => $.get(closeButton));

			var button_2 = $.sibling(button_1, 2);
			var img_2 = $.child(button_2);
			let classes;

			$.reset(button_2);
			$.reset(div_1);
			$.bind_this(div_1, ($$value) => $.set(lightbox, $$value), () => $.get(lightbox));

			$.template_effect(() => {
				$.set_attribute(div_1, 'aria-label', alt() || "图片预览");
				$.set_attribute(button_2, 'aria-label', $.get(zoomed) ? "还原图片" : "放大图片");
				classes = $.set_class(img_2, 1, 'wx-image-full svelte-4pwf6j', null, classes, { 'is-zoomed': $.get(zoomed) });
				$.set_attribute(img_2, 'src', src());
				$.set_attribute(img_2, 'alt', alt());
				$.set_attribute(img_2, 'data-fit', fit());
			});

			$.delegated('click', div_1, (event) => {
				if (event.target === event.currentTarget) $.set(open, false);
			});

			$.delegated('keydown', div_1, (event) => {
				if ($.get(lightbox) !== undefined) trapTabKey(event, $.get(lightbox));
			});

			$.delegated('click', button_1, () => $.set(open, false));
			$.delegated('click', button_2, () => $.set(zoomed, !$.get(zoomed)));
			$.append($$anchor, div_1);
		};

		$.if(node_1, ($$render) => {
			if ($.get(open)) $$render(consequent_2);
		});
	}

	$.append($$anchor, fragment);
	$.pop();
}

$.delegate(['click', 'keydown']);
