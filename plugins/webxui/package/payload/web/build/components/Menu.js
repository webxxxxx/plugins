import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { tick } from "svelte";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";
import { resolveFloatingPosition } from "./floating.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'items',
	'open',
	'placement',
	'trigger',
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

var root = $.from_html(`<div class="wx-menu-separator svelte-70nvtj" role="separator"></div>`);
var root_1 = $.from_html(`<button type="button" class="wx-menu-item svelte-70nvtj" role="menuitem" tabindex="-1"> </button>`);
var root_2 = $.from_html(`<div class="wx-menu-panel svelte-70nvtj" role="menu" tabindex="-1" data-menu-panel=""></div>`);
var root_3 = $.from_html(`<div><div class="wx-menu-trigger svelte-70nvtj" role="button" tabindex="0" aria-haspopup="menu" data-menu-trigger=""><!></div> <!></div>`);

export default function Menu($$anchor, $$props) {
	const /** `{ key, label, disabled?, separator? }[]`。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		open = $.prop($$props, 'open', 15, false),
		placement = $.prop($$props, 'placement', 3, "bottom"),
		rest = $.rest_props($$props, rest_excludes);

	const triggerId = `wx-menu-trigger-${instanceId}`;
	const panelId = `wx-menu-panel-${instanceId}`;

	const entries = $.derived(() => {
		if (!Array.isArray(items())) return [];

		return items().flatMap((entry, index) => {
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;
			const separator = record.separator === true;
			const key = typeof record.key === "string" && record.key !== "" ? record.key : `item-${index}`;
			const label = typeof record.label === "string" ? record.label : separator ? "" : key;

			return [
				{ key, label, disabled: record.disabled === true, separator }
			];
		});
	});

	let wrapperElement = $.state(void 0);
	let panelElement = $.state(void 0);
	let triggerElement = $.state(void 0);
	let wasOpen = false;
	let focusOnOpen = false;
	let restoreFocus = true;
	let actualPlacement = $.state("bottom");
	let top = $.state(0);
	let left = $.state(0);

	function show() {
		if (open()) return;

		focusOnOpen = true;
		open(true);
		$$props.actions?.open?.({ open: true });
	}

	function hide(focusTrigger = true) {
		if (!open()) return;

		restoreFocus = focusTrigger;
		open(false);
		$$props.actions?.close?.({ open: false });
	}

	function toggle() {
		if (open()) hide(); else show();
	}

	function select(entry) {
		if (entry.disabled) return;

		$$props.actions?.select?.({ key: entry.key });
		hide();
	}

	function enabledItems() {
		if ($.get(panelElement) === undefined) return [];

		return [
			...$.get(panelElement).querySelectorAll('[role="menuitem"]:not([disabled])')
		];
	}

	function focusItem(index) {
		const buttons = enabledItems();

		if (buttons.length === 0) return;

		const bounded = (index % buttons.length + buttons.length) % buttons.length;

		buttons[bounded]?.focus();
	}

	$.user_effect(() => {
		if (open() && !wasOpen) {
			wasOpen = true;

			if (focusOnOpen) void tick().then(() => focusItem(0));

			focusOnOpen = false;
		} else if (!open() && wasOpen) {
			wasOpen = false;

			if (restoreFocus) $.get(triggerElement)?.focus();

			restoreFocus = true;
		}
	});

	$.user_effect(() => {
		if (!open()) return;

		const onPointerDown = (event) => {
			if (!(event.target instanceof Node)) return;
			if ($.get(wrapperElement)?.contains(event.target) === true) return;

			hide();
		};

		const onKeydown = (event) => {
			if (event.key === "Escape") hide();
		};

		document.addEventListener("pointerdown", onPointerDown);
		window.addEventListener("keydown", onKeydown);

		return () => {
			document.removeEventListener("pointerdown", onPointerDown);
			window.removeEventListener("keydown", onKeydown);
		};
	});

	$.user_effect(() => {
		if (!open() || $.get(wrapperElement) === undefined || $.get(panelElement) === undefined) return;

		const triggerRect = $.get(wrapperElement).getBoundingClientRect();
		const panelRect = $.get(panelElement).getBoundingClientRect();

		const position = resolveFloatingPosition(
			{
				top: triggerRect.top,
				left: triggerRect.left,
				width: triggerRect.width,
				height: triggerRect.height
			},
			{
				top: 0,
				left: 0,
				width: panelRect.width,
				height: panelRect.height
			},
			placement(),
			{ width: window.innerWidth, height: window.innerHeight }
		);

		$.set(actualPlacement, position.placement, true);
		$.set(top, position.top, true);
		$.set(left, position.left, true);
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

	$.attribute_effect(div, ($0) => ({ ...rest, class: 'wx-menu', style: $.get(inlineStyle), ...$0 }), [() => accessibilityAttributes($$props.a11y)], void 0, void 0, 'svelte-70nvtj');

	var div_1 = $.child(div);
	var node = $.child(div_1);

	$.snippet(node, () => $$props.trigger ?? $.noop);
	$.reset(div_1);
	$.bind_this(div_1, ($$value) => $.set(triggerElement, $$value), () => $.get(triggerElement));

	var node_1 = $.sibling(div_1, 2);

	{
		var consequent_1 = ($$anchor) => {
			var div_2 = root_2();
			let styles;

			$.each(div_2, 21, () => $.get(entries), (entry) => entry.key, ($$anchor, entry) => {
				var fragment = $.comment();
				var node_2 = $.first_child(fragment);

				{
					var consequent = ($$anchor) => {
						var div_3 = root();

						$.append($$anchor, div_3);
					};

					var alternate = ($$anchor) => {
						var button = root_1();
						var text = $.only_child(button, true);

						$.template_effect(() => {
							button.disabled = $.get(entry).disabled;
							$.set_attribute(button, 'aria-disabled', $.get(entry).disabled ? "true" : undefined);
							$.set_attribute(button, 'data-menu-key', $.get(entry).key);
							$.set_text(text, $.get(entry).label);
						});

						$.delegated('click', button, () => select($.get(entry)));
						$.append($$anchor, button);
					};

					$.if(node_2, ($$render) => {
						if ($.get(entry).separator) $$render(consequent); else $$render(alternate, -1);
					});
				}

				$.append($$anchor, fragment);
			});

			$.reset(div_2);
			$.bind_this(div_2, ($$value) => $.set(panelElement, $$value), () => $.get(panelElement));

			$.template_effect(() => {
				$.set_attribute(div_2, 'id', panelId);
				$.set_attribute(div_2, 'aria-labelledby', triggerId);
				$.set_attribute(div_2, 'data-placement', $.get(actualPlacement));
				styles = $.set_style(div_2, '', styles, { top: `${$.get(top)}px`, left: `${$.get(left)}px` });
			});

			$.delegated('keydown', div_2, (event) => {
				const buttons = enabledItems();
				const index = buttons.indexOf(document.activeElement);

				switch (event.key) {
					case "ArrowDown":
						event.preventDefault();
						focusItem(index + 1);
						break;

					case "ArrowUp":
						event.preventDefault();
						focusItem(index - 1);
						break;

					case "Home":
						event.preventDefault();
						focusItem(0);
						break;

					case "End":
						event.preventDefault();
						focusItem(buttons.length - 1);
						break;

					case "Escape":
						event.preventDefault();
						hide();
						break;

					case "Tab":
						// Tab 是离开菜单，不把焦点拉回 trigger。
						hide(false);
						break;
				}
			});

			$.append($$anchor, div_2);
		};

		$.if(node_1, ($$render) => {
			if (open()) $$render(consequent_1);
		});
	}

	$.reset(div);
	$.bind_this(div, ($$value) => $.set(wrapperElement, $$value), () => $.get(wrapperElement));

	$.template_effect(() => {
		$.set_attribute(div_1, 'id', triggerId);
		$.set_attribute(div_1, 'aria-expanded', open());
		$.set_attribute(div_1, 'aria-controls', open() ? panelId : undefined);
	});

	$.delegated('click', div_1, toggle);

	$.delegated('keydown', div_1, (event) => {
		if (event.key === "Enter" || event.key === " " || event.key === "ArrowDown") {
			event.preventDefault();
			show();
		}
	});

	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
