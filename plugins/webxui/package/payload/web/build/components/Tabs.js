import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { normalizeTabs } from "./tabs.js";
import { nextEnabledIndex } from "./roving.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'tabs',
	'panels',
	'children',
	'selected',
	'activeKey',
	'variant',
	'closable',
	'allPanels',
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

var root_1 = $.from_html(`<button type="button" class="wx-tabs-close svelte-70jsss"><span aria-hidden="true">×</span></button>`);
var root_2 = $.from_html(`<div role="tab"><span class="wx-tabs-label"> </span> <!></div>`);
var root_3 = $.from_html(`<div class="wx-tabs-panel svelte-70jsss" role="tabpanel" tabindex="0"><!></div>`);
var root_4 = $.from_html(`<div><div class="wx-tabs-bar svelte-70jsss" role="tablist"></div> <!></div>`);

export default function Tabs($$anchor, $$props) {
	const /** 标签：`{ label, key?, value?, child?, disabled?, closable? }[]` 或字符串数组。 */
	/** AOT 编译出的面板 snippet（每个 tab 一个）；运行时走 children。 */
	/** 运行时：当前面板内容由适配器按选中下标渲染。 */
	/** 当前下标（bindable，runtime 适配器用它切换 Slot 的 tab）。 */
	/** 当前标签 key（bindable，写回 dataModel）；空串表示未指定。 */
	/** 外观：underline 下划线标签；pill 胶囊标签（控制台/设置面板）。 */
	/** 全局可关闭：每个标签都显示关闭按钮；单项也能用 `closable` 覆盖。 */
	/** AOT vanilla：一次性渲染所有面板，用 hidden 切换；runtime 保持单面板。 */
	instanceId = $.props_id();

	$.push($$props, true);

	let tabs = $.prop($$props, 'tabs', 19, () => []),
		selected = $.prop($$props, 'selected', 15, 0),
		activeKey = $.prop($$props, 'activeKey', 15, ""),
		variant = $.prop($$props, 'variant', 3, "underline"),
		closable = $.prop($$props, 'closable', 3, false),
		allPanels = $.prop($$props, 'allPanels', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	const items = $.derived(() => normalizeTabs(tabs(), closable()));

	const active = $.derived(() => {
		if ($.get(items).length === 0) return 0;

		if (activeKey() !== "") {
			const matched = $.get(items).findIndex((item) => item.key === activeKey());

			if (matched >= 0 && !$.get(items)[matched].disabled) return matched;
		}

		const fallback = Math.min(Math.max(0, Math.trunc(selected())), $.get(items).length - 1);

		if (!$.get(items)[fallback].disabled) return fallback;

		const firstEnabled = $.get(items).findIndex((item) => !item.disabled);

		return firstEnabled >= 0 ? firstEnabled : fallback;
	});

	// activeKey 由宿主改变时，把下标同步给 runtime 的 Slot / AOT 的 selected。
	$.user_effect(() => {
		if (selected() !== $.get(active)) selected($.get(active));
	});

	function select(index) {
		const item = $.get(items)[index];

		if (item === undefined || item.disabled) return;

		selected(index);
		activeKey(item.key);
		$$props.actions?.tabChange?.({ index, key: item.key });
	}

	function closeTab(event, index) {
		event.stopPropagation();

		const item = $.get(items)[index];

		if (item === undefined || item.disabled) return;

		// 只通知宿主；tabs 数组的增删由数据模型决定，组件不偷偷改配置。
		$$props.actions?.tabClose?.({ index, key: item.key });
	}

	let root = $.state(void 0);

	function focusTab(index) {
		$.get(root)?.querySelector(`[data-tab-index="${index}"]`)?.focus();
	}

	function onTabKeydown(event, index) {
		if (event.target !== event.currentTarget) return;

		const enabled = $.get(items).flatMap((item, itemIndex) => item.disabled ? [] : [itemIndex]);

		if (enabled.length === 0) return;

		const next = nextEnabledIndex(enabled, index, event.key);

		if (next !== undefined) {
			event.preventDefault();
			select(next);
			focusTab(next);

			return;
		}

		if (event.key === "Enter" || event.key === " ") {
			event.preventDefault();
			select(index);
		}
	}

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

	var div = root_4();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-tabs',
			'data-variant': variant(),
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-70jsss'
	);

	var div_1 = $.child(div);

	$.each(div_1, 23, () => $.get(items), (item) => item.key, ($$anchor, item, index) => {
		var div_2 = root_2();
		let classes;
		var span = $.child(div_2);
		var text = $.only_child(span, true);
		var node = $.sibling(span, 2);

		{
			var consequent = ($$anchor) => {
				var button = root_1();

				$.template_effect(() => {
					$.set_attribute(button, 'aria-label', `关闭 ${$.get(item).label ?? ''}`);
					$.set_attribute(button, 'tabindex', $.get(index) === $.get(active) ? 0 : -1);
					button.disabled = $.get(item).disabled;
				});

				$.delegated('click', button, (event) => closeTab(event, $.get(index)));
				$.append($$anchor, button);
			};

			$.if(node, ($$render) => {
				if ($.get(item).closable) $$render(consequent);
			});
		}

		$.reset(div_2);

		$.template_effect(() => {
			classes = $.set_class(div_2, 1, 'wx-tabs-tab svelte-70jsss', null, classes, {
				'is-active': $.get(index) === $.get(active),
				'is-disabled': $.get(item).disabled
			});

			$.set_attribute(div_2, 'id', `wx-tab-${instanceId}-${$.get(index) ?? ''}`);
			$.set_attribute(div_2, 'aria-selected', $.get(index) === $.get(active));

			$.set_attribute(div_2, 'aria-controls', allPanels()
				? `wx-tabpanel-${instanceId}-${$.get(index)}`
				: `wx-tabpanel-${instanceId}`);

			$.set_attribute(div_2, 'aria-disabled', $.get(item).disabled ? "true" : undefined);
			$.set_attribute(div_2, 'tabindex', $.get(index) === $.get(active) ? 0 : -1);
			$.set_attribute(div_2, 'data-tab-index', $.get(index));
			$.set_attribute(div_2, 'data-tab-key', $.get(item).key);
			$.set_text(text, $.get(item).label);
		});

		$.delegated('click', div_2, () => select($.get(index)));
		$.delegated('keydown', div_2, (event) => onTabKeydown(event, $.get(index)));
		$.append($$anchor, div_2);
	});

	$.reset(div_1);

	var node_1 = $.sibling(div_1, 2);

	{
		var consequent_2 = ($$anchor) => {
			var fragment = $.comment();
			var node_2 = $.first_child(fragment);

			$.each(node_2, 17, () => $.get(items), $.index, ($$anchor, _, index) => {
				var div_3 = root_3();

				$.set_attribute(div_3, 'data-tab-panel', index);

				var node_3 = $.child(div_3);

				{
					var consequent_1 = ($$anchor) => {
						var fragment_1 = $.comment();
						var node_4 = $.first_child(fragment_1);

						$.snippet(node_4, () => $$props.panels[index]);
						$.append($$anchor, fragment_1);
					};

					$.if(node_3, ($$render) => {
						if ($$props.panels[index] !== undefined) $$render(consequent_1);
					});
				}

				$.reset(div_3);

				$.template_effect(() => {
					$.set_attribute(div_3, 'id', `wx-tabpanel-${instanceId}-${index}`);
					$.set_attribute(div_3, 'aria-labelledby', `wx-tab-${instanceId}-${index}`);
					$.set_attribute(div_3, 'hidden', index !== $.get(active));
				});

				$.append($$anchor, div_3);
			});

			$.append($$anchor, fragment);
		};

		var alternate_1 = ($$anchor) => {
			var div_4 = root_3();
			var node_5 = $.child(div_4);

			{
				var consequent_3 = ($$anchor) => {
					var fragment_2 = $.comment();
					var node_6 = $.first_child(fragment_2);

					$.snippet(node_6, () => $$props.panels[$.get(active)]);
					$.append($$anchor, fragment_2);
				};

				var alternate = ($$anchor) => {
					var fragment_3 = $.comment();
					var node_7 = $.first_child(fragment_3);

					$.snippet(node_7, () => $$props.children ?? $.noop);
					$.append($$anchor, fragment_3);
				};

				$.if(node_5, ($$render) => {
					if ($$props.panels !== undefined && $$props.panels[$.get(active)] !== undefined) $$render(consequent_3); else $$render(alternate, -1);
				});
			}

			$.reset(div_4);

			$.template_effect(() => {
				$.set_attribute(div_4, 'id', `wx-tabpanel-${instanceId}`);
				$.set_attribute(div_4, 'aria-labelledby', `wx-tab-${instanceId}-${$.get(active) ?? ''}`);
				$.set_attribute(div_4, 'data-tab-panel', $.get(active));
			});

			$.append($$anchor, div_4);
		};

		$.if(node_1, ($$render) => {
			if (allPanels() && $$props.panels !== undefined) $$render(consequent_2); else $$render(alternate_1, -1);
		});
	}

	$.reset(div);
	$.bind_this(div, ($$value) => $.set(root, $$value), () => $.get(root));
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
