import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { trapTabKey } from "./focus.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'title',
	'side',
	'size',
	'open',
	'closable',
	'mask',
	'actions',
	'trigger',
	'content',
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

var root = $.from_html(`<div class="wx-drawer-trigger svelte-1t8q8z5" role="button" tabindex="0" data-drawer-trigger=""><!></div>`);
var root_1 = $.from_html(`<button type="button" class="wx-drawer-backdrop svelte-1t8q8z5" aria-label="关闭抽屉" data-drawer-backdrop=""></button>`);
var root_2 = $.from_html(`<button type="button" class="wx-drawer-close svelte-1t8q8z5" aria-label="关闭" data-drawer-close="">×</button>`);
var root_3 = $.from_html(`<!> <div class="wx-drawer-panel svelte-1t8q8z5" role="dialog" aria-modal="true" tabindex="-1" data-drawer-panel=""><header class="wx-drawer-head svelte-1t8q8z5"><h2 class="wx-drawer-title svelte-1t8q8z5"> </h2> <!></header> <div class="wx-drawer-content"><!></div></div>`, 1);
var root_4 = $.from_html(`<div><!> <!></div>`);

export default function Drawer($$anchor, $$props) {
	$.push($$props, true);

	let title = $.prop($$props, 'title', 3, ""),
		side = $.prop($$props, 'side', 3, "right"),
		size = $.prop($$props, 'size', 3, 320),
		open = $.prop($$props, 'open', 15, false),
		closable = $.prop($$props, 'closable', 3, true),
		mask = $.prop($$props, 'mask', 3, true),
		rest = $.rest_props($$props, rest_excludes);

	/** 抽屉贴边方向。 */
	/** 宽度（left/right）或高度（top/bottom），DIP。 */
	/** 受控/可绑定开关。 */
	/** 是否渲染遮罩；点击遮罩关闭。 */
	let closeButton = $.state(void 0);

	let triggerElement = $.state(void 0);
	let panelElement = $.state(void 0);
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

	// 焦点只在 effect 里保存/还原一次，show/hide 不重复处理。
	$.user_effect(() => {
		if (open() && !wasOpen) {
			wasOpen = true;
			previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
			($.get(closeButton) ?? $.get(panelElement))?.focus?.();
		} else if (!open() && wasOpen) {
			wasOpen = false;

			const target = previousFocus ?? $.get(triggerElement);

			target?.focus?.();
			previousFocus = null;
		}
	});

	$.user_effect(() => {
		if (!open()) return;

		const onKeydown = (event) => {
			if (event.key !== "Escape" || !closable()) return;

			event.preventDefault();
			hide();
		};

		window.addEventListener("keydown", onKeydown);

		return () => window.removeEventListener("keydown", onKeydown);
	});

	const DEFAULT_DRAWER_SIZE = 320;

	const panelDimension = $.derived(() => Number.isFinite(size())
		? `${Math.max(0, Math.trunc(size()))}px`
		: `${DEFAULT_DRAWER_SIZE}px`);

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

	const panelDimensionStyle = $.derived(() => side() === "left" || side() === "right"
		? $$props.width !== undefined ? "" : `width:${$.get(panelDimension)}`
		: $$props.height !== undefined ? "" : `height:${$.get(panelDimension)}`);

	var div = root_4();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-drawer',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1t8q8z5'
	);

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
		var consequent_3 = ($$anchor) => {
			var fragment = root_3();
			var node_3 = $.first_child(fragment);

			{
				var consequent_1 = ($$anchor) => {
					var button = root_1();

					$.delegated('click', button, hide);
					$.append($$anchor, button);
				};

				$.if(node_3, ($$render) => {
					if (mask()) $$render(consequent_1);
				});
			}

			var div_2 = $.sibling(node_3, 2);
			var header = $.child(div_2);
			var h2 = $.child(header);
			var text = $.only_child(h2, true);
			var node_4 = $.sibling(h2, 2);

			{
				var consequent_2 = ($$anchor) => {
					var button_1 = root_2();

					$.bind_this(button_1, ($$value) => $.set(closeButton, $$value), () => $.get(closeButton));
					$.delegated('click', button_1, hide);
					$.append($$anchor, button_1);
				};

				$.if(node_4, ($$render) => {
					if (closable()) $$render(consequent_2);
				});
			}

			$.reset(header);

			var div_3 = $.sibling(header, 2);
			var node_5 = $.child(div_3);

			$.snippet(node_5, () => $$props.content ?? $.noop);
			$.reset(div_3);
			$.reset(div_2);
			$.bind_this(div_2, ($$value) => $.set(panelElement, $$value), () => $.get(panelElement));

			$.template_effect(() => {
				$.set_attribute(div_2, 'aria-label', title() === "" ? "抽屉" : title());
				$.set_attribute(div_2, 'data-side', side());
				$.set_style(div_2, $.get(panelDimensionStyle));
				$.set_text(text, title());
			});

			$.delegated('keydown', div_2, (event) => trapTabKey(event, $.get(panelElement)));
			$.append($$anchor, fragment);
		};

		$.if(node_2, ($$render) => {
			if (open()) $$render(consequent_3);
		});
	}

	$.reset(div);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
