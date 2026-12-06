// Keystone 디자인 — antd(5.x) 색. PJT Block의 ui/src/antTheme.ts(밝게)와 main.tsx(어둡게)에서 뽑았다.
// theme.css의 토큰과 값이 같아야 한다(한쪽을 바꾸면 다른 쪽도 바꾼다).
//
// 쓰는 법:
//   import { ConfigProvider } from 'antd';
//   import { lightTheme, darkTheme } from './antd-theme';
//   import { useMode } from './mode';   // mode.ts 맨 아래 React 예시 참고
//   <ConfigProvider theme={useMode() === 'dark' ? darkTheme : lightTheme}>…</ConfigProvider>
//
// 어두운 화면에서는 theme.css 13번(antd 덧칠)도 함께 있어야 체크·라디오·스위치 표시가 보인다.
import { theme } from 'antd';
import type { MappingAlgorithm, ThemeConfig } from 'antd';

export const FONT = "'Pretendard Variable', Pretendard, 'Malgun Gothic', sans-serif";

/** 밝은 화면(라이트 미니멀): 차콜 주 단추, 골드는 고른 표시에만. */
export const lightTheme: ThemeConfig = {
  token: {
    colorPrimary: '#1f1f1f',
    colorLink: '#8a6a32',
    colorInfo: '#8a6a32',
    colorError: '#c8372d',
    colorSuccess: '#3f6b4f',
    colorText: '#1f1f1f',
    colorTextSecondary: '#6b6660',
    colorBorder: '#ddd6cb',
    colorBorderSecondary: '#ece8e0',
    colorBgLayout: '#fafaf8',
    borderRadius: 6,
    fontFamily: FONT,
    fontSize: 13,
  },
  components: {
    Table: { headerBg: '#faf8f4', headerColor: '#6b6660', rowHoverBg: '#faf6ef', rowSelectedBg: '#f6f0e7', rowSelectedHoverBg: '#f2e9db', borderColor: '#f0ece5', cellPaddingBlockSM: 8 },
    Tabs: { inkBarColor: '#c8a46a', itemSelectedColor: '#1f1f1f', itemHoverColor: '#8a6a32' },
    Button: { primaryShadow: 'none' },
  },
};

/**
 * antd의 어두운 계산법은 준 색을 바탕색과 섞어 조금 어둡게 바꾼다(골드 #c8a46a가 #ad8e5d가 된다).
 * 회사 색과 뜻 색(붉은색·녹색)은 준 값 그대로 쓰게 되돌린다.
 */
export const keepGiven: MappingAlgorithm = (seed, map) => ({
  ...(map ?? theme.darkAlgorithm(seed)),
  colorPrimary: seed.colorPrimary,
  colorPrimaryText: seed.colorPrimary,
  colorInfo: seed.colorInfo,
  colorInfoText: seed.colorInfo,
  colorError: seed.colorError,
  colorErrorText: seed.colorError,
  colorSuccess: seed.colorSuccess,
  colorSuccessText: seed.colorSuccess,
  colorLink: seed.colorLink,
});

/** 어두운 바탕에서는 그림자가 잘 안 보인다. 떠 있는 것(창, 펼친 목록, 알림)은 가는 선 + 짙은 그림자. */
export const DARK_SHADOW = '0 0 0 1px #48433f, 0 6px 16px 0 rgba(0, 0, 0, 0.36), 0 9px 28px 8px rgba(0, 0, 0, 0.24)';

/**
 * 어두운 화면. 바탕은 차콜, 글자는 아이보리, 강조와 주 단추는 골드(그 위 글자는 차콜), 입력칸·단추 테두리는 스톤 그레이.
 * 대비는 직접 계산해 맞췄다(보통 글자 4.5 이상, 단추·입력칸 테두리 3 이상).
 */
export const darkTheme: ThemeConfig = {
  algorithm: [theme.darkAlgorithm, keepGiven],
  token: {
    colorPrimary: '#c8a46a',
    colorLink: '#c8a46a',
    colorInfo: '#c8a46a',
    colorError: '#ec8379',
    colorSuccess: '#86bd9a',
    colorBgBase: '#1f1f1f',
    colorTextBase: '#f7f5f0',
    // 바탕: 화면 < 카드·표·입력칸 < 떠 있는 것
    colorBgLayout: '#1f1f1f',
    colorBgContainer: '#272625',
    colorBgElevated: '#2b2928',
    // 글자: 아이보리 > 보조 > 설명·아이콘 > 입력칸 안내 글
    colorText: '#f7f5f0',
    colorTextSecondary: '#b9b0aa',
    colorTextTertiary: '#a09a94',
    colorTextPlaceholder: '#948f8a',
    colorBorder: '#888888',
    colorBorderSecondary: '#3b3734',
    // 골드: 올리면 조금 밝게, 누르면 조금 어둡게
    colorPrimaryHover: '#d4b88c',
    colorPrimaryActive: '#b49461',
    colorPrimaryTextHover: '#d4b88c',
    colorPrimaryTextActive: '#b49461',
    colorPrimaryBorder: '#c8a46a',
    colorPrimaryBorderHover: '#d4b88c',
    colorLinkHover: '#d4b88c',
    colorLinkActive: '#b49461',
    colorErrorActive: '#d87b71',
    colorErrorBorderHover: '#e3a198',
    colorErrorTextActive: '#d87b71',
    // 입력칸 초점 띠: 계산법 값은 거의 안 보여(대비 1.2) 골드로
    controlOutline: 'rgba(200, 164, 106, 0.6)',
    colorErrorOutline: 'rgba(236, 131, 121, 0.6)',
    // 색 꼬리표(반려·진행·승인)도 밝은 뜻 색에서
    red: '#ec8379',
    green: '#86bd9a',
    blue: '#8ab0e6',
    // 고른 줄·항목의 옅은 골드 바탕
    colorPrimaryBg: '#3a352d',
    colorPrimaryBgHover: '#443d31',
    // 색으로 채운 바탕(주 단추, 고른 날, 알림 숫자) 위 글자는 차콜
    colorTextLightSolid: '#1f1f1f',
    // 말풍선: 웜 베이지 바탕 + 차콜 글자
    colorBgSpotlight: '#e9dcd8',
    boxShadow: DARK_SHADOW,
    boxShadowSecondary: DARK_SHADOW,
    borderRadius: 6,
    fontFamily: FONT,
    fontSize: 13,
  },
  components: {
    Table: { headerBg: '#2f2c29', headerColor: '#b9b0aa', rowHoverBg: '#35322e', borderColor: '#322f2d', cellPaddingBlockSM: 8 },
    Tabs: { inkBarColor: '#c8a46a', itemSelectedColor: '#f7f5f0', itemHoverColor: '#d4b88c' },
    Button: { primaryShadow: 'none' },
  },
};

/*
  어두운 화면에서 antd가 흰색으로 굳혀 그리는 표시(체크 표시, 고른 라디오 점, 켠 스위치 손잡이)는
  골드 바탕 위에서 안 보인다(대비 2.34). theme.css 13번이 차콜(7.04)로 바꾼다. theme.css를 안 쓰면 아래를 CSS에 넣는다.

  :root[data-theme='dark'] .ant-checkbox-checked:not(.ant-checkbox-disabled)::after { border-color: #1f1f1f; }
  :root[data-theme='dark'] .ant-radio-checked:not(.ant-radio-disabled)::after { background-color: #1f1f1f; }
  :root[data-theme='dark'] .ant-switch.ant-switch-checked .ant-switch-handle::before { background-color: #1f1f1f; }
  :root[data-theme='dark'] .ant-popover .ant-popover-container { box-shadow: 0 0 0 1px #48433f, 0 6px 16px 0 rgba(0,0,0,.36), 0 9px 28px 8px rgba(0,0,0,.24); }
*/
