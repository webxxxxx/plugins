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
	'title',
	'open',
	'size',
	'actions',
	'trigger',
	'content',
	'footer',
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

var root = $.from_html(`<div class="wx-modal-trigger svelte-4m39uf" role="button" tabindex="0" data-modal-trigger=""><!></div>`);
var root_1 = $.from_html(`<footer class="wx-modal-foot svelte-4m39uf"><!></footer>`);
var root_2 = $.from_html(`<button type="button" class="wx-modal-backdrop svelte-4m39uf" aria-label="关闭对话框" data-modal-backdrop=""></button> <div class="wx-modal-dialog svelte-4m39uf" role="dialog" aria-modal="true" tabindex="-1" data-modal-dialog=""><header class="wx-modal-head svelte-4m39uf"><h2 class="wx-modal-title svelte-4m39uf"> </h2> <button type="button" class="wx-modal-close svelte-4m39uf" aria-label="关闭" data-modal-close="">×</button></header> <div class="wx-modal-content svelte-4m39uf"><!></div> <!></div>`, 1);
var root_3 = $.from_html(`<div><!> <!></div>`);

export default function Modal($$anchor, $$props) {
	$.push($$props, true);

	let title = $.prop($$props, 'title', 3, ""),
		open = $.prop($$props, 'open', 15, false),
		size = $.prop($$props, 'size', 3, "md"),
		rest = $.rest_props($$props, rest_excludes);

	/** 受控开关；可绑定到 dataModel。用户关闭会写回 false。 */
	/** 对话框宽度：sm 360 / md 480 / lg 720。 */
	/** 触发区（点击打开对话框）。 */
	/** 对话框内容。 */
	/** 对话框底部操作区。 */
	let closeButton = $.state(void 0);

	let dialogElement = $.state(void 0);
	let triggerElement = $.state(void 0);

	/** 打开前的焦点，关闭后还原。 */
	let previousFocus = null;

	let wasOpen = false;

	function show() {
		if (open()) return;

		open(true);
		$$props.actions?.open?.({ open: true });
	}

	function hide() {
		if (!open()) return;

		open(false);
		$$props.actions?.close?.({ open: false });
	}

	// 受控 open：无论由 trigger、外部数据还是 Esc 改变，都统一处理焦点。
	$.user_effect(() => {
		if (open() === wasOpen) return;

		wasOpen = open();

		if (open()) {
			previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
			$.get(closeButton)?.focus();

			return;
		}

		const target = $.get(triggerElement) ?? previousFocus;

		target?.focus?.();
		previousFocus = null;
	});

	// 打开时 Esc 关闭；焦点陷阱由 dialog 的 keydown 处理。
	$.user_effect(() => {
		if (!open()) return;

		const onKeydown = (event) => {
			if (event.key !== "Escape") return;

			event.preventDefault();

			// 统一走 hide()：保证 close action 与焦点还原不会被绕过。
			hide();
		};

		window.addEventListener("keydown", onKeydown);

		return () => window.removeEventListener("keydown", onKeydown);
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

	var div = root_3();

	$.attribute_effect(div, ($0) => ({ ...rest, class: 'wx-modal', style: $.get(inlineStyle), ...$0 }), [() => accessibilityAttributes($$props.a11y)], void 0, void 0, 'svelte-4m39uf');

	var node = $.child(div);

	{
		var consequent = ($$anchor) => {
			var div_1 = root();
			var node_1 = $.child(div_1);

			$.snippet(node_1, () => $$props.trigger);
			$.reset(div_1);
			$.bind_this(div_1, ($$value) => $.set(triggerElement, $$value), () => $.get(triggerElement));
			$.delegated('click', div_1, show);

			$.delegated('keydown', div_1, (event) => {
				if (event.key !== "Enter" && event.key !== " ") return;

				event.preventDefault();
				show();
			});

			$.append($$anchor, div_1);
		};

		$.if(node, ($$render) => {
			if ($$props.trigger) $$render(consequent);
		});
	}

	var node_2 = $.sibling(node, 2);

	{
		var consequent_2 = ($$anchor) => {
			var fragment = root_2();
			var button = $.first_child(fragment);
			var div_2 = $.sibling(button, 2);
			var header = $.child(div_2);
			var h2 = $.child(header);
			var text = $.only_child(h2, true);
			var button_1 = $.sibling(h2, 2);

			$.bind_this(button_1, ($$value) => $.set(closeButton, $$value), () => $.get(closeButton));
			$.reset(header);

			var div_3 = $.sibling(header, 2);
			var node_3 = $.child(div_3);

			$.snippet(node_3, () => $$props.content ?? $.noop);
			$.reset(div_3);

			var node_4 = $.sibling(div_3, 2);

			{
				var consequent_1 = ($$anchor) => {
					var footer_1 = root_1();
					var node_5 = $.child(footer_1);

					$.snippet(node_5, () => $$props.footer);
					$.reset(footer_1);
					$.append($$anchor, footer_1);
				};

				$.if(node_4, ($$render) => {
					if ($$props.footer) $$render(consequent_1);
				});
			}

			$.reset(div_2);
			$.bind_this(div_2, ($$value) => $.set(dialogElement, $$value), () => $.get(dialogElement));

			$.template_effect(() => {
				$.set_attribute(div_2, 'aria-label', title() === "" ? "对话框" : title());
				$.set_attribute(div_2, 'data-size', size());
				$.set_text(text, title());
			});

			$.delegated('click', button, hide);
			$.delegated('keydown', div_2, (event) => trapTabKey(event, $.get(dialogElement)));
			$.delegated('click', button_1, hide);
			$.append($$anchor, fragment);
		};

		$.if(node_2, ($$render) => {
			if (open()) $$render(consequent_2);
		});
	}

	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
